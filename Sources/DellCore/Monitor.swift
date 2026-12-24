import Foundation
import DDCBridge
import Darwin

public final class Monitor {
    private let service: UnsafeMutableRawPointer
    public let registryID: UInt64
    public let identity: EDID
    private let cacheContext: CapabilityContext
    public var id: String { "\(identity.model):\(identity.serial)" }

    init(_ device: DDCDevice, identity: EDID, edid: [UInt8]) {
        service = device.service!
        registryID = device.registry_id
        self.identity = identity
        cacheContext = CapabilityContext(edidDigest: CapabilityCache.digest(Data(edid)),
                                         registryID: device.registry_id, bootSession: Self.bootSession)
    }
    deinit { ddc_close(service) }

    private static let bootSession: String = {
        var count = 0
        guard sysctlbyname("kern.bootsessionuuid", nil, &count, nil, 0) == 0, count > 1 else { return "" }
        var bytes = [CChar](repeating: 0, count: count)
        guard sysctlbyname("kern.bootsessionuuid", &bytes, &count, nil, 0) == 0 else { return "" }
        return String(cString: bytes)
    }()

    public static func connected() throws -> [Monitor] {
        var devices = [DDCDevice](repeating: DDCDevice(), count: 32)
        let count = ddc_enumerate(&devices, Int32(devices.count))
        guard count >= 0 else { throw DellError.invalid("IOAV backend unavailable. Requires Apple Silicon macOS and a directly connected external display.") }
        var result: [Monitor] = []
        for var device in devices.prefix(Int(count)) {
            let bytes = withUnsafeBytes(of: &device.edid) { Array($0.prefix(Int(device.edid_length))) }
            if let identity = try? EDID(bytes), identity.vendor == "DEL" {
                result.append(Monitor(device, identity: identity, edid: bytes))
            } else { ddc_close(device.service) }
        }
        return result.sorted { $0.id < $1.id }
    }
    public static func select(_ selector: String?, from monitors: [Monitor]) throws -> Monitor {
        let matches = monitors.filter {
            selector == nil || $0.id == selector || $0.identity.model == selector ||
            $0.identity.model.replacingOccurrences(of: "DELL ", with: "") == selector || $0.identity.serial == selector
        }
        guard matches.count == 1 else {
            throw DellError.invalid(matches.isEmpty ? "No matching connected Dell monitor." : "Multiple monitors match; use --monitor MODEL:SERIAL.")
        }
        return matches[0]
    }

    private func send(_ payload: [UInt8]) throws {
        let packet = DDCPacket.request(payload)
        let status = packet.withUnsafeBufferPointer { ddc_write(service, $0.baseAddress, UInt32($0.count)) }
        if status != 0 { throw DellError.transport(status) }
    }
    private func receive(_ count: Int) throws -> [UInt8] {
        var buffer = [UInt8](repeating: 0, count: count)
        let status = ddc_read(service, &buffer, UInt32(count))
        if status != 0 { throw DellError.transport(status) }
        return buffer
    }
    private func query<T>(_ payload: [UInt8], count: Int, decode: ([UInt8]) throws -> T) throws -> T {
        var last: Error = DellError.malformed("No reply.")
        for _ in 0..<3 {
            do {
                // DDPM's M1DDCCI sends a query twice, with 60ms between transactions.
                for _ in 0..<2 {
                    usleep(60_000)
                    try send(payload)
                }
                usleep(60_000)
                return try decode(receive(count))
            } catch DellError.unsupported(let code) { throw DellError.unsupported(code) }
            catch { last = error; usleep(100_000) }
        }
        throw last
    }
    public func read(_ code: UInt8) throws -> VCPValue {
        try query([1, code], count: 12) { try DDCPacket.vcp($0, code: code) }
    }
    public func write(_ code: UInt8, value: UInt16) throws {
        usleep(60_000)
        try send([3, code, UInt8(value >> 8), UInt8(value & 255)])
        usleep(100_000)
    }
    public func capabilitiesText() throws -> String {
        var bytes: [UInt8] = []
        while bytes.count < 8192 {
            let offset = bytes.count
            let chunk: [UInt8] = try query([0xf3, UInt8(offset >> 8), UInt8(offset & 255)], count: 38) {
                let p = try DDCPacket.payload($0)
                guard p.count >= 3, p[0] == 0xe3, Int(p[1]) * 256 + Int(p[2]) == offset else {
                    throw DellError.malformed("Capabilities offset/opcode mismatch.")
                }
                return Array(p.dropFirst(3))
            }
            if chunk.isEmpty { break }
            if let end = chunk.firstIndex(of: 0) {
                bytes += chunk.prefix(end)
                break
            }
            bytes += chunk
        }
        guard bytes.count < 8192, let text = String(bytes: bytes, encoding: .ascii), !text.isEmpty else {
            throw DellError.malformed("Empty, excessive or invalid capability string.")
        }
        return text
    }
    public func capabilities() throws -> Capabilities { try Capabilities(capabilitiesText()) }

    // Cache only read-only discovery. Writes always fetch capabilities directly from the display.
    public func statusCapabilities(refresh: Bool = false) throws -> CapabilitySnapshot {
        let cache = CapabilityCache()
        if !refresh, let text = cache.load(cacheContext) {
            return CapabilitySnapshot(capabilities: try Capabilities(text), source: "cache")
        }
        if refresh { cache.invalidate(cacheContext) }
        let text = try capabilitiesText()
        let capabilities = try Capabilities(text)
        try? cache.store(text, context: cacheContext)
        return CapabilitySnapshot(capabilities: capabilities, source: "display")
    }

    private func writeLevel(_ code: UInt8, value: UInt16, old: VCPValue) throws -> VCPValue {
        if old.current == value { return old }
        try write(code, value: value)
        let actual = try read(code)
        guard actual.current == value else {
            throw DellError.invalid("Write not verified: requested \(value), read \(actual.current). Check HDR, preset, auto brightness or another controller.")
        }
        return actual
    }

    public func setLevel(_ code: UInt8, percent: Int) throws -> VCPValue {
        guard (0...100).contains(percent) else { throw DellError.invalid("Level must be 0...100.") }
        let old = try read(code)
        let value = try LevelAdjustment.absolute(percent: percent, maximum: old.maximum)
        return try writeLevel(code, value: value, old: old)
    }

    public func adjustLevel(_ code: UInt8, delta: Int) throws -> VCPValue {
        guard [UInt8(0x10), 0x12].contains(code), (-100...100).contains(delta), delta != 0 else {
            throw DellError.invalid("Only brightness/contrast adjustments of 1...100 percentage points are allowed.")
        }
        let old = try read(code)
        let value = try LevelAdjustment.relative(current: old.current, maximum: old.maximum, delta: delta)
        return try writeLevel(code, value: value, old: old)
    }
    public func setAutoBrightness(_ enabled: Bool) throws -> VCPValue {
        guard try capabilities().supportsAutoBrightness(model: identity.model) else { throw DellError.unsupported(0x66) }
        let old = try read(0x66)
        guard DDCPacket.autoBrightness(old.current) != nil else {
            throw DellError.invalid("Unknown automatic-brightness bit state; refusing to write.")
        }
        let value = DDCPacket.settingAutoBrightness(old.current, enabled: enabled)
        try write(0x66, value: value)
        let actual = try read(0x66)
        guard actual.current == value else { throw DellError.invalid("Auto brightness write was not verified.") }
        return actual
    }
    public func setInput(_ input: UInt16) throws {
        guard try capabilities().features[0x60]?.contains(input) == true else {
            throw DellError.invalid("Input \(InputSource.name(input)) is not advertised by this monitor.")
        }
        try write(0x60, value: input)
        // Switching away can remove the DDC transport, so no readback is promised.
    }
}

public final class BusLock {
    private var descriptor: Int32 = -1
    public init() throws {
        let directory = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".cache/dellctl")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        descriptor = open(directory.appendingPathComponent("ddc.lock").path, O_CREAT | O_RDWR | O_NOFOLLOW, 0o600)
        guard descriptor >= 0 else { throw DellError.invalid("Cannot open DDC lock.") }
        let deadline = Date().addingTimeInterval(20)
        while flock(descriptor, LOCK_EX | LOCK_NB) != 0 {
            guard Date() < deadline else {
                close(descriptor); descriptor = -1
                throw DellError.invalid("Another dellctl command is busy.")
            }
            usleep(50_000)
        }
    }
    deinit { if descriptor >= 0 { flock(descriptor, LOCK_UN); close(descriptor) } }
}
