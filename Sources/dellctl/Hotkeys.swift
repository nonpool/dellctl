import Foundation
import Carbon
import DellCore

final class HotkeyRunner {
    let bindings: [Binding]
    private var references: [EventHotKeyRef] = []
    private var handler: EventHandlerRef?
    private let queue = DispatchQueue(label: "dellctl.hotkeys")
    private let gate = DispatchSemaphore(value: 1)
    init(_ bindings: [Binding]) { self.bindings = bindings }

    func register() throws {
        guard !bindings.isEmpty else { throw DellError.invalid("No bindings. Use hotkeys bind first.") }
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let status = InstallEventHandler(GetApplicationEventTarget(), { _, event, context in
            guard let event, let context else { return OSStatus(eventNotHandledErr) }
            var id = EventHotKeyID()
            let status = GetEventParameter(event, EventParamName(kEventParamDirectObject),
                EventParamType(typeEventHotKeyID), nil, MemoryLayout<EventHotKeyID>.size, nil, &id)
            guard status == noErr, id.signature == 0x44454c4c else { return OSStatus(eventNotHandledErr) }
            Unmanaged<HotkeyRunner>.fromOpaque(context).takeUnretainedValue().activate(Int(id.id))
            return noErr
        }, 1, &type, Unmanaged.passUnretained(self).toOpaque(), &handler)
        guard status == noErr else { throw DellError.invalid("Cannot install hotkey handler: \(status).") }
        for (index, binding) in bindings.enumerated() {
            let key = try Hotkey(binding.key)
            var reference: EventHotKeyRef?
            let status = RegisterEventHotKey(key.keyCode, key.modifiers,
                EventHotKeyID(signature: 0x44454c4c, id: UInt32(index)), GetApplicationEventTarget(), 0, &reference)
            guard status == noErr, let reference else {
                throw DellError.invalid("Cannot register \(binding.key): \(status). Shortcut may be in use.")
            }
            references.append(reference)
        }
    }
    private func activate(_ index: Int) {
        guard bindings.indices.contains(index), gate.wait(timeout: .now()) == .success else { return }
        let binding = bindings[index]
        queue.async {
            defer { self.gate.signal() }
            do {
                let lock = try BusLock()
                defer { withExtendedLifetime(lock) {} }
                let monitor = try Monitor.select(binding.monitor, from: Monitor.connected())
                let current = binding.inputs.count > 1 ? try monitor.read(0x60).current : 0
                let next = try binding.next(after: current)
                try monitor.setInput(next)
                fputs("\(binding.key): \(monitor.id) -> \(InputSource.name(next)) (sent)\n", stderr)
            } catch { fputs("\(binding.key): \(error)\n", stderr) }
        }
    }
    deinit {
        references.forEach { UnregisterEventHotKey($0) }
        if let handler { RemoveEventHandler(handler) }
    }
}

enum Agent {
    static let label = "local.dellctl.hotkeys"
    static var url: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/LaunchAgents/\(label).plist")
    }
    static func launchctl(_ arguments: [String], tolerateFailure: Bool = false) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        process.arguments = arguments
        try process.run()
        process.waitUntilExit()
        guard tolerateFailure || process.terminationStatus == 0 else {
            throw DellError.invalid("launchctl failed (\(process.terminationStatus)).")
        }
    }
    static func install() throws {
        let config = try HotkeyConfig.load()
        guard !config.bindings.isEmpty else { throw DellError.invalid("Create a hotkey binding before installing.") }
        let executable = Bundle.main.executableURL?.resolvingSymlinksInPath().path
            ?? URL(fileURLWithPath: CommandLine.arguments[0]).standardizedFileURL.path
        let logs = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Logs/dellctl")
        try FileManager.default.createDirectory(at: logs, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        let plist: [String: Any] = [
            "Label": label, "ProgramArguments": [executable, "hotkeys", "run"], "RunAtLoad": true,
            "KeepAlive": ["SuccessfulExit": false], "ThrottleInterval": 10, "LimitLoadToSessionType": "Aqua",
            "EnvironmentVariables": ["DELLCTL_CONFIG": HotkeyConfig.url.path],
            "StandardOutPath": logs.appendingPathComponent("hotkeys.log").path,
            "StandardErrorPath": logs.appendingPathComponent("hotkeys.log").path
        ]
        let domain = "gui/\(getuid())"
        if FileManager.default.fileExists(atPath: url.path) {
            try launchctl(["bootout", "\(domain)/\(label)"], tolerateFailure: true)
        }
        try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0).write(to: url, options: .atomic)
        try launchctl(["bootstrap", domain, url.path])
        print("Installed \(url.path). Logs: \(logs.path)/hotkeys.log")
    }
    static func uninstall() throws {
        try launchctl(["bootout", "gui/\(getuid())/\(label)"], tolerateFailure: true)
        if FileManager.default.fileExists(atPath: url.path) { try FileManager.default.removeItem(at: url) }
        print("Hotkey agent removed; bindings retained.")
    }
}
