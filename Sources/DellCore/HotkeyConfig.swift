import Foundation

public struct Hotkey: Equatable {
    public let keyCode: UInt32
    public let modifiers: UInt32
    public let normalized: String
    public init(_ text: String) throws {
        let parts = text.lowercased().split(separator: "+", omittingEmptySubsequences: false).map(String.init)
        guard parts.count >= 2, let key = parts.last else { throw DellError.invalid("Use a chord such as ctrl+alt+cmd+1.") }
        let flags: [String: UInt32] = ["cmd": 256, "shift": 512, "alt": 2048, "ctrl": 4096]
        var mask: UInt32 = 0
        for part in parts.dropLast() {
            guard let flag = flags[part], mask & flag == 0 else {
                throw DellError.invalid("Invalid or repeated modifier '\(part)'. Use ctrl, alt, cmd, shift.")
            }
            mask |= flag
        }
        guard mask & (256 | 2048 | 4096) != 0 else { throw DellError.invalid("Use ctrl, alt or cmd, not shift alone.") }
        let codes: [String: UInt32] = [
            "a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,"b":11,
            "q":12,"w":13,"e":14,"r":15,"y":16,"t":17,"1":18,"2":19,"3":20,"4":21,
            "6":22,"5":23,"=":24,"9":25,"7":26,"-":27,"8":28,"0":29,"]":30,
            "o":31,"u":32,"[":33,"i":34,"p":35,"return":36,"l":37,"j":38,
            "'":39,"k":40,";":41,"\\":42,",":43,"/":44,"n":45,"m":46,".":47,
            "tab":48,"space":49,"escape":53,"f1":122,"f2":120,"f3":99,"f4":118,
            "f5":96,"f6":97,"f7":98,"f8":100,"f9":101,"f10":109,"f11":103,
            "f12":111,"left":123,"right":124,"down":125,"up":126
        ]
        guard let code = codes[key] else { throw DellError.invalid("Unsupported hotkey key '\(key)'.") }
        keyCode = code
        modifiers = mask
        normalized = (["ctrl","alt","shift","cmd"].filter { mask & flags[$0]! != 0 } + [key]).joined(separator: "+")
    }
}

public struct Binding: Codable, Equatable {
    public let key: String
    public let monitor: String
    public let inputs: [String]
    public init(key: String, monitor: String, inputs: [String]) throws {
        self.key = try Hotkey(key).normalized
        guard !monitor.isEmpty, !inputs.isEmpty else { throw DellError.invalid("A binding needs a monitor and inputs.") }
        let values = try inputs.map(InputSource.parse)
        guard Set(values).count == values.count else { throw DellError.invalid("Repeated inputs in cycle.") }
        self.monitor = monitor
        self.inputs = values.map(InputSource.name)
    }
    public func next(after current: UInt16) throws -> UInt16 {
        let values = try inputs.map(InputSource.parse)
        guard !values.isEmpty else { throw DellError.invalid("Empty input cycle.") }
        guard let index = values.firstIndex(of: current & 255) else { return values[0] }
        return values[(index + 1) % values.count]
    }
}

public struct HotkeyConfig: Codable {
    public var version = 1
    public var bindings: [Binding] = []
    public init() {}
    public static var url: URL {
        if let path = ProcessInfo.processInfo.environment["DELLCTL_CONFIG"], !path.isEmpty {
            return URL(fileURLWithPath: path).standardizedFileURL
        }
        return FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".config/dellctl/hotkeys.json")
    }
    public static func load() throws -> HotkeyConfig {
        guard FileManager.default.fileExists(atPath: url.path) else { return HotkeyConfig() }
        let config = try JSONDecoder().decode(HotkeyConfig.self, from: Data(contentsOf: url))
        guard config.version == 1 else { throw DellError.invalid("Unsupported hotkey config version.") }
        var keys = Set<String>()
        for binding in config.bindings {
            let checked = try Binding(key: binding.key, monitor: binding.monitor, inputs: binding.inputs)
            guard keys.insert(checked.key).inserted else { throw DellError.invalid("Duplicate hotkey \(checked.key).") }
        }
        return config
    }
    public func save() throws {
        try FileManager.default.createDirectory(at: Self.url.deletingLastPathComponent(), withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(self).write(to: Self.url, options: .atomic)
    }
}
