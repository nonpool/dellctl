import Testing
@testable import DellCore

struct ProtocolTests {
    func reply(_ payload: [UInt8]) -> [UInt8] {
        let bytes = [UInt8(0x6e), UInt8(0x80 | payload.count)] + payload
        return bytes + [bytes.reduce(UInt8(0x50), ^)]
    }
    @Test func requestPackets() {
        #expect(DDCPacket.request([1, 0x10]) == [0x82, 1, 0x10, 0xac])
        #expect(DDCPacket.request([3, 0x10, 0, 50]) == [0x84, 3, 0x10, 0, 50, 0x9a])
    }
    @Test func readAndPadding() throws {
        let bytes = reply([2, 0, 0x10, 0, 0, 100, 0, 53]) + [0]
        #expect(try DDCPacket.vcp(bytes, code: 0x10) == VCPValue(current: 53, maximum: 100))
    }
    @Test func corruptReplies() {
        var bytes = reply([2, 0, 0x10, 0, 0, 100, 0, 53])
        bytes[9] ^= 1
        #expect(throws: (any Error).self) { try DDCPacket.vcp(bytes, code: 0x10) }
        #expect(throws: (any Error).self) { try DDCPacket.payload([0x6e, 0x88, 2]) }
        #expect(throws: (any Error).self) { try DDCPacket.vcp(reply([2, 0, 0x12, 0, 0, 100, 0, 53]), code: 0x10) }
        #expect(throws: (any Error).self) { try DDCPacket.payload([0, 0, 0]) }
    }
    @Test func unsupportedDistinctFromZero() throws {
        do {
            _ = try DDCPacket.vcp(reply([2, 1, 0x66, 0, 0, 0, 0, 0]), code: 0x66)
            Issue.record("Expected unsupported error")
        } catch DellError.unsupported(0x66) {
        } catch {
            Issue.record("Wrong error: \(error)")
        }
        #expect(try DDCPacket.vcp(reply([2, 0, 0x10, 0, 0, 100, 0, 0]), code: 0x10).current == 0)
    }
    @Test func automaticBrightnessPreservesOtherBits() {
        #expect(DDCPacket.autoBrightness(0x42) == true)
        #expect(DDCPacket.autoBrightness(0x41) == false)
        #expect(DDCPacket.autoBrightness(0x40) == nil)
        for raw in UInt16.min...UInt16.max {
            let on = DDCPacket.settingAutoBrightness(raw, enabled: true)
            let off = DDCPacket.settingAutoBrightness(raw, enabled: false)
            #expect(on & 0xfffc == raw & 0xfffc)
            #expect(off & 0xfffc == raw & 0xfffc)
            #expect(on & 3 == 2)
            #expect(off & 3 == 1)
        }
    }
    @Test func capabilities() throws {
        let caps = try Capabilities("(prot(monitor)model(U2725QE)vcp(10 12 60( 19 0F 11) 66(00F2) F5(100 1101 1D00))mccs_ver(2.1))")
        #expect(caps.features[0x60] == [0x19, 0x0f, 0x11])
        #expect(caps.features[0x66] == [0xf2])
        #expect(caps.features[0x10] == [])
        #expect(caps.features[0x20] == nil)
        #expect(caps.features[0xf5] == [0x100, 0x1101, 0x1d00])
        #expect(throws: (any Error).self) { try Capabilities("(vcp(10 60(11)") }
        #expect(throws: (any Error).self) { try Capabilities("(model(U2725QE))") }
        #expect(throws: (any Error).self) { try Capabilities("(vcp(ZZ))") }
    }
    @Test func edid() throws {
        var bytes = [UInt8](repeating: 0, count: 128)
        bytes.replaceSubrange(0..<8, with: [0,255,255,255,255,255,255,0])
        bytes[8] = 0x10; bytes[9] = 0xac
        bytes[57] = 0xfc
        bytes.replaceSubrange(59..<72, with: Array("DELL U2725QE\n".utf8))
        bytes[75] = 0xff
        bytes.replaceSubrange(77..<90, with: Array("73KM934\n     ".utf8))
        bytes[127] = 0 &- bytes.prefix(127).reduce(UInt8(0), &+)
        let edid = try EDID(bytes)
        #expect(edid.vendor == "DEL")
        #expect(edid.model == "DELL U2725QE")
        #expect(edid.serial == "73KM934")
        bytes[10] ^= 1
        #expect(throws: (any Error).self) { try EDID(bytes) }
    }
    @Test func automaticBrightnessCapabilityGate() throws {
        #expect(try Capabilities("(vcp(66(00F2)))").supportsAutoBrightness(model: "U2725QE"))
        #expect(try !Capabilities("(vcp(66(0002)))").supportsAutoBrightness(model: "unknown"))
        #expect(try !Capabilities("(vcp(10 12))").supportsAutoBrightness(model: "U2723QE"))
        #expect(try Capabilities("(vcp(10 12))").supportsAutoBrightness(model: "DELL U5226KW"))
    }
    @Test func inputSourcesAndCycles() throws {
        #expect(try InputSource.parse("thunderbolt") == 0x19)
        #expect(try InputSource.parse("0x1B") == 0x1b)
        #expect(throws: (any Error).self) { try InputSource.parse("hdmi3") }
        let binding = try Binding(key: "CMD+ctrl+alt+i", monitor: "DELL:123", inputs: ["hdmi1", "dp1", "thunderbolt"])
        #expect(try binding.next(after: 0x1111) == 0x0f)
        #expect(try binding.next(after: 0x1919) == 0x11)
        #expect(try binding.next(after: 0) == 0x11)
        #expect(throws: (any Error).self) { try Binding(key: "ctrl+i", monitor: "m", inputs: ["hdmi1", "0x11"]) }
    }
    @Test func hotkeys() throws {
        let key = try Hotkey("CMD+alt+ctrl+1")
        #expect(key.normalized == "ctrl+alt+cmd+1")
        #expect(key.keyCode == 18)
        #expect(key.modifiers == 256 | 2048 | 4096)
        for invalid in ["1", "shift+a", "ctrl+ctrl+a", "ctrl+", "ctrl+bad", "meta+a", "ctrl++a"] {
            #expect(throws: (any Error).self) { try Hotkey(invalid) }
        }
    }
    @Test func missingMonitorFails() {
        #expect(throws: (any Error).self) { try Monitor.select(nil, from: []) }
        #expect(throws: (any Error).self) { try Monitor.select("missing", from: []) }
    }
}
