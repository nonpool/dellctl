import Foundation
import DellCore
import Carbon
import AppKit
import Darwin

let help = """
dellctl - direct Dell DDC/CI control (Apple Silicon, macOS 13+)

  dellctl list [--json] [--brief | --refresh] [--timings]
  dellctl status --monitor MODEL|SERIAL|MODEL:SERIAL [--json] [--refresh] [--timings]
  dellctl inputs --monitor MONITOR [--json]
  dellctl capabilities --monitor MONITOR
  dellctl set brightness|contrast 0...100 --monitor MONITOR
  dellctl set auto-brightness on|off --monitor MONITOR
  dellctl increase|decrease brightness|contrast [STEP] --monitor MONITOR
  dellctl input INPUT --monitor MONITOR [--dry-run]
  dellctl doctor

  dellctl hotkeys bind --key ctrl+alt+cmd+1 --monitor MONITOR --input hdmi1
  dellctl hotkeys bind --key ctrl+alt+cmd+i --monitor MONITOR --cycle hdmi1,dp1
  dellctl hotkeys list [--json]
  dellctl hotkeys unbind --key CHORD
  dellctl hotkeys check
  dellctl hotkeys run
  dellctl hotkeys install|uninstall

Input switching can disconnect this Mac; switching back needs a surviving DDC
path or monitor OSD. Hotkeys use physical US-layout key positions.
After changing bindings, restart run or repeat install. No sudo is needed.
Increase/decrease (aliases inc/dec) use percentage points, default 5, clamped
to the display range. --brief lists identities without querying VCP values.
Only capabilities are cached; levels and input status are always read live.
"""

struct Arguments {
    var words: [String] = []
    var options: [String: String] = [:]
    var flags = Set<String>()
    init(_ args: [String]) throws {
        var i = 0
        while i < args.count {
            let arg = args[i]
            if ["--json", "--dry-run", "--brief", "--refresh", "--timings"].contains(arg) {
                guard flags.insert(arg).inserted else { throw DellError.invalid("Repeated option \(arg).") }
            } else if arg.hasPrefix("--") {
                guard ["--monitor","--key","--input","--cycle"].contains(arg),
                      i + 1 < args.count, !args[i+1].hasPrefix("--"), options[arg] == nil else {
                    throw DellError.invalid("Unknown, repeated or incomplete option \(arg).")
                }
                i += 1
                options[arg] = args[i]
            } else { words.append(arg) }
            i += 1
        }
    }
    func validate(options allowed: Set<String> = [], flags permitted: Set<String> = []) throws {
        guard Set(options.keys).isSubset(of: allowed), flags.isSubset(of: permitted) else {
            throw DellError.invalid("Option is not valid for this command.")
        }
    }
    func required(_ key: String) throws -> String {
        guard let value = options[key], !value.isEmpty else { throw DellError.invalid("Missing \(key).") }
        return value
    }
}

func json<T: Encodable>(_ value: T) throws {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
    print(String(decoding: try encoder.encode(value), as: UTF8.self))
}

final class Timings {
    let enabled: Bool
    private let start = ProcessInfo.processInfo.systemUptime
    init(enabled: Bool) { self.enabled = enabled }
    private func report(_ label: String, since: TimeInterval) {
        if enabled {
            fputs(String(format: "timing %@: %.3f s\n", label, ProcessInfo.processInfo.systemUptime - since), stderr)
        }
    }
    func measure<T>(_ label: String, _ operation: () throws -> T) rethrows -> T {
        let start = ProcessInfo.processInfo.systemUptime
        defer { report(label, since: start) }
        return try operation()
    }
    func finish() { report("total", since: start) }
}

struct Reading: Encodable {
    let state: String
    var current: UInt16?
    var maximum: UInt16?
    var enabled: Bool?
    var name: String?
    var error: String?
    init(_ monitor: Monitor, code: UInt8, supported: Bool? = nil) {
        if supported == false { state = "unsupported"; return }
        do {
            let value = try monitor.read(code)
            current = value.current
            maximum = value.maximum
            if code == 0x66 {
                enabled = DDCPacket.autoBrightness(value.current)
                state = enabled == nil ? "unknown" : "ok"
            } else {
                state = "ok"
                if code == 0x60 { name = InputSource.name(value.current & 255) }
            }
        } catch DellError.unsupported(_) { state = "unsupported" }
        catch { state = "error"; self.error = String(describing: error) }
    }
    var display: String {
        if state != "ok" { return error.map { "\(state): \($0)" } ?? state }
        if let enabled { return enabled ? "on" : "off" }
        if let name { return name }
        return "\(current ?? 0)/\(maximum ?? 0)"
    }
}
struct Status: Encodable {
    let id: String
    let model: String
    let serial: String
    let connected = true
    let brightness: Reading
    let contrast: Reading
    let autoBrightness: Reading
    let input: Reading
    let capabilityError: String?
    let capabilitiesSource: String?
    init(_ monitor: Monitor, refresh: Bool, timings: Timings) {
        id = monitor.id; model = monitor.identity.model; serial = monitor.identity.serial
        brightness = timings.measure("\(monitor.id) brightness") { Reading(monitor, code: 0x10) }
        contrast = timings.measure("\(monitor.id) contrast") { Reading(monitor, code: 0x12) }
        input = timings.measure("\(monitor.id) input") { Reading(monitor, code: 0x60) }
        var caps: Capabilities?
        var message: String?
        var source: String?
        do {
            let snapshot = try timings.measure("\(monitor.id) capabilities") {
                try monitor.statusCapabilities(refresh: refresh)
            }
            caps = snapshot.capabilities
            source = snapshot.source
        } catch { message = String(describing: error) }
        capabilityError = message
        capabilitiesSource = source
        autoBrightness = timings.measure("\(monitor.id) auto-brightness") {
            Reading(monitor, code: 0x66, supported: caps.map { $0.supportsAutoBrightness(model: monitor.identity.model) })
        }
    }
}

func hotkeys(_ args: Arguments) throws {
    guard args.words.count == 2 else { throw DellError.invalid(help) }
    switch args.words[1] {
    case "list":
        try args.validate(flags: ["--json"])
        let config = try HotkeyConfig.load()
        if args.flags.contains("--json") { try json(config) }
        else {
            if config.bindings.isEmpty { print("No hotkey bindings.") }
            for binding in config.bindings { print("\(binding.key)  \(binding.monitor)  \(binding.inputs.joined(separator: " -> "))") }
        }
    case "bind":
        try args.validate(options: ["--key","--monitor","--input","--cycle"])
        guard (args.options["--input"] != nil) != (args.options["--cycle"] != nil) else {
            throw DellError.invalid("Specify exactly one of --input or --cycle.")
        }
        let key = try args.required("--key")
        let selector = try args.required("--monitor")
        let sources = (args.options["--input"] ?? args.options["--cycle"]!).components(separatedBy: ",")
        let lock = try BusLock()
        defer { withExtendedLifetime(lock) {} }
        let monitor = try Monitor.select(selector, from: Monitor.connected())
        let binding = try Binding(key: key, monitor: monitor.id, inputs: sources)
        let caps = try monitor.capabilities()
        for value in try binding.inputs.map(InputSource.parse) {
            guard caps.features[0x60]?.contains(value) == true else { throw DellError.invalid("Input \(InputSource.name(value)) is not advertised.") }
        }
        var config = try HotkeyConfig.load()
        config.bindings.removeAll { (try? Hotkey($0.key).normalized) == binding.key }
        config.bindings.append(binding)
        try config.save()
        print("Bound \(binding.key) -> \(binding.monitor): \(binding.inputs.joined(separator: ", ")). Restart the hotkey runner to apply.")
    case "unbind":
        try args.validate(options: ["--key"])
        let key = try Hotkey(args.required("--key")).normalized
        var config = try HotkeyConfig.load()
        config.bindings.removeAll { (try? Hotkey($0.key).normalized) == key }
        try config.save()
        print("Removed \(key). Restart the hotkey runner to apply.")
    case "run", "check":
        try args.validate()
        NSApplication.shared.setActivationPolicy(.prohibited)
        let runner = HotkeyRunner(try HotkeyConfig.load().bindings)
        try runner.register()
        if args.words[1] == "check" { print("Registered \(runner.bindings.count) hotkeys successfully; released on exit.") }
        else {
            print("Listening for \(runner.bindings.count) hotkeys. Ctrl-C to stop.")
            fflush(stdout)
            withExtendedLifetime(runner) { NSApplication.shared.run() }
        }
    case "install":
        try args.validate()
        try Agent.install()
    case "uninstall":
        try args.validate()
        try Agent.uninstall()
    default: throw DellError.invalid(help)
    }
}

func main() throws {
    let raw = Array(CommandLine.arguments.dropFirst())
    if raw.isEmpty || raw == ["--help"] || raw == ["help"] { print(help); return }
    if raw == ["--version"] { print("dellctl 0.2.0"); return }
    let args = try Arguments(raw)
    if args.words.first == "hotkeys" { try hotkeys(args); return }
    guard let command = args.words.first else { throw DellError.invalid(help) }
    var adjustment: (feature: String, code: UInt8, delta: Int)?
    switch command {
    case "list", "status":
        let flags: Set<String> = command == "list" ? ["--json", "--brief", "--refresh", "--timings"] : ["--json", "--refresh", "--timings"]
        try args.validate(options: command == "list" ? [] : ["--monitor"], flags: flags)
        guard args.words.count == 1, !args.flags.isSuperset(of: ["--brief", "--refresh"]) else {
            throw DellError.invalid("Use list [--brief OR --refresh], or status [--refresh].")
        }
    case "inputs":
        try args.validate(options: ["--monitor"], flags: ["--json", "--timings"])
        guard args.words.count == 1 else { throw DellError.invalid(help) }
    case "capabilities":
        try args.validate(options: ["--monitor"])
        guard args.words.count == 1 else { throw DellError.invalid(help) }
    case "set":
        try args.validate(options: ["--monitor"])
        guard args.words.count == 3 else { throw DellError.invalid(help) }
    case "increase", "decrease", "inc", "dec":
        try args.validate(options: ["--monitor"])
        guard (2...3).contains(args.words.count),
              ["brightness", "contrast"].contains(args.words[1]),
              let step = Int(args.words.count == 3 ? args.words[2] : "5"), (1...100).contains(step) else {
            throw DellError.invalid("Use increase|decrease brightness|contrast [1...100]; default step is 5 percentage points.")
        }
        let sign = ["increase", "inc"].contains(command) ? 1 : -1
        adjustment = (args.words[1], args.words[1] == "brightness" ? 0x10 : 0x12, sign * step)
    case "input":
        try args.validate(options: ["--monitor"], flags: ["--dry-run"])
        guard args.words.count == 2 else { throw DellError.invalid(help) }
    case "doctor":
        try args.validate()
        guard args.words.count == 1 else { throw DellError.invalid(help) }
    default: throw DellError.invalid(help)
    }
    let timings = Timings(enabled: args.flags.contains("--timings"))
    defer { timings.finish() }
    let lock = try timings.measure("lock") { try BusLock() }
    defer { withExtendedLifetime(lock) {} }
    let monitors = try timings.measure("enumeration") { try Monitor.connected() }
    if command == "doctor" {
        print("Backend: IOAVService DDC/CI (no DDPM library or process dependency)")
        print("Dell monitors: \(monitors.count)")
        print("Config: \(HotkeyConfig.url.path)")
        print("DDC/CI must be enabled in monitor OSD. Quit competing control apps if reads are unstable.")
        guard !monitors.isEmpty else { throw DellError.invalid("No reachable Dell IOAV services. USB-only/DisplayLink and Intel are not supported by this backend.") }
        return
    }
    if command == "list" || command == "status" {
        let selected = command == "list" ? monitors : [try Monitor.select(args.options["--monitor"], from: monitors)]
        if args.flags.contains("--brief") {
            struct Identity: Encodable {
                let id: String
                let model: String
                let serial: String
                let connected = true
            }
            let identities = selected.map { Identity(id: $0.id, model: $0.identity.model, serial: $0.identity.serial) }
            if args.flags.contains("--json") { try json(identities) }
            else {
                if identities.isEmpty { print("No connected Dell monitors found through IOAV.") }
                identities.forEach { print($0.id) }
            }
            return
        }
        let statuses = selected.map { Status($0, refresh: args.flags.contains("--refresh"), timings: timings) }
        if args.flags.contains("--json") { try json(statuses) }
        else {
            if statuses.isEmpty { print("No connected Dell monitors found through IOAV.") }
            for status in statuses {
                print("\(status.id)\n  brightness \(status.brightness.display)  contrast \(status.contrast.display)  auto-brightness \(status.autoBrightness.display)  input \(status.input.display)")
                if let error = status.capabilityError { print("  capabilities: \(error)") }
            }
        }
        return
    }
    let monitor = try Monitor.select(args.options["--monitor"], from: monitors)
    if let adjustment {
        let result = try monitor.adjustLevel(adjustment.code, delta: adjustment.delta)
        let sign = adjustment.delta > 0 ? "+" : ""
        print("\(monitor.id) \(adjustment.feature) \(sign)\(adjustment.delta)pp -> \(result.current)/\(result.maximum) (verified)")
        return
    }
    switch command {
    case "capabilities": print(try monitor.capabilitiesText())
    case "inputs":
        let values = try monitor.capabilities().features[0x60] ?? []
        let current = try monitor.read(0x60).current & 255
        struct Input: Encodable { let name: String; let code: UInt16; let active: Bool }
        let inputs = values.map { Input(name: InputSource.name($0), code: $0, active: $0 == current) }
        if args.flags.contains("--json") { try json(inputs) }
        else { for input in inputs { print("\(input.active ? "*" : " ") \(input.name)  \(String(format: "0x%02X", input.code))") } }
    case "set":
        let feature = args.words[1], value = args.words[2]
        if feature == "auto-brightness" {
            guard ["on","off"].contains(value) else { throw DellError.invalid("Expected on or off.") }
            let result = try monitor.setAutoBrightness(value == "on")
            print("\(monitor.id) auto-brightness \(value) (verified, raw \(result.current))")
        } else {
            guard ["brightness","contrast"].contains(feature), let percent = Int(value) else {
                throw DellError.invalid("Expected brightness|contrast 0...100, or auto-brightness on|off.")
            }
            let result = try monitor.setLevel(feature == "brightness" ? 0x10 : 0x12, percent: percent)
            print("\(monitor.id) \(feature) \(result.current)/\(result.maximum) (verified)")
        }
    case "input":
        let value = try InputSource.parse(args.words[1])
        if args.flags.contains("--dry-run") {
            guard try monitor.capabilities().features[0x60]?.contains(value) == true else { throw DellError.invalid("Input not advertised.") }
            print("Would send VCP 0x60 = \(String(format: "0x%02X", value)) to \(monitor.id).")
        } else {
            try monitor.setInput(value)
            print("\(monitor.id) input \(InputSource.name(value)) (sent; switching away may prevent readback)")
        }
    default: break
    }
}

do { try main() }
catch {
    fputs("dellctl: \(error)\n", stderr)
    exit(1)
}
