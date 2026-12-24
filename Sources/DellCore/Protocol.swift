import Foundation

public enum DellError: Error, CustomStringConvertible {
    case invalid(String), transport(Int32), malformed(String), unsupported(UInt8)
    public var description: String {
        switch self {
        case .invalid(let message), .malformed(let message): return message
        case .transport(let code): return String(format: "I2C error 0x%08X; enable DDC/CI, check cable, wake display, or quit other monitor-control apps.", code)
        case .unsupported(let code): return String(format: "Display does not support VCP 0x%02X.", code)
        }
    }
}

public struct VCPValue: Codable, Equatable {
    public let current: UInt16
    public let maximum: UInt16
}

public enum DDCPacket {
    public static func request(_ payload: [UInt8]) -> [UInt8] {
        let bytes = [UInt8(0x80 | payload.count)] + payload
        return bytes + [bytes.reduce(0x3f, ^)]
    }
    public static func payload(_ bytes: [UInt8]) throws -> [UInt8] {
        guard bytes.count >= 3, bytes[0] == 0x6e, bytes[1] & 0x80 != 0 else {
            throw DellError.malformed("Invalid DDC reply header.")
        }
        let count = Int(bytes[1] & 0x7f)
        guard count + 3 <= bytes.count, bytes.prefix(count + 3).reduce(UInt8(0x50), ^) == 0 else {
            throw DellError.malformed("Truncated DDC reply or checksum mismatch.")
        }
        return Array(bytes[2..<(2 + count)])
    }
    public static func vcp(_ bytes: [UInt8], code: UInt8) throws -> VCPValue {
        let p = try payload(bytes)
        guard p.count == 8, p[0] == 0x02, p[2] == code else {
            throw DellError.malformed("Unexpected VCP reply (another controller may be using DDC).")
        }
        if p[1] == 1 { throw DellError.unsupported(code) }
        guard p[1] == 0 else { throw DellError.malformed("VCP error result \(p[1]).") }
        return VCPValue(current: UInt16(p[6]) << 8 | UInt16(p[7]),
                        maximum: UInt16(p[4]) << 8 | UInt16(p[5]))
    }
    public static func autoBrightness(_ value: UInt16) -> Bool? {
        if value & 2 != 0 { return true }
        if value & 1 != 0 { return false }
        return nil
    }
    public static func settingAutoBrightness(_ value: UInt16, enabled: Bool) -> UInt16 {
        (value & 0xfffc) | (enabled ? 2 : 1)
    }
}

public struct EDID {
    public let model: String
    public let serial: String
    public let vendor: String
    public init(_ bytes: [UInt8]) throws {
        guard bytes.count >= 128, Array(bytes.prefix(8)) == [0,255,255,255,255,255,255,0],
              bytes.prefix(128).reduce(UInt8(0), &+) == 0 else {
            throw DellError.malformed("Invalid EDID.")
        }
        let manufacturer = UInt16(bytes[8]) << 8 | UInt16(bytes[9])
        let letters = [10,5,0].map { UInt8((manufacturer >> $0) & 31) + 64 }
        vendor = String(bytes: letters, encoding: .ascii) ?? "???"
        var name = "", textSerial = ""
        for offset in stride(from: 54, through: 108, by: 18) {
            guard bytes[offset] == 0, bytes[offset+1] == 0, bytes[offset+2] == 0 else { continue }
            let text = String(bytes: bytes[(offset+5)..<(offset+18)], encoding: .ascii)?
                .trimmingCharacters(in: .whitespacesAndNewlines.union(.controlCharacters)) ?? ""
            if bytes[offset+3] == 0xfc { name = text }
            if bytes[offset+3] == 0xff { textSerial = text }
        }
        model = name.isEmpty ? String(format: "%@-%04X", vendor, UInt16(bytes[10]) | UInt16(bytes[11]) << 8) : name
        serial = textSerial.isEmpty
            ? String(format: "%08X", UInt32(bytes[12]) | UInt32(bytes[13]) << 8 | UInt32(bytes[14]) << 16 | UInt32(bytes[15]) << 24)
            : textSerial
    }
}

// MCCS capabilities are a nested grammar, not a flat list of hexadecimal words.
public struct Capabilities {
    public let features: [UInt8: [UInt16]]
    public func supportsAutoBrightness(model: String) -> Bool {
        // StringUtil isSupportALSWithDisplay: in DDPM 2.3.0.2005.
        if model.replacingOccurrences(of: "DELL ", with: "") == "U5226KW" { return true }
        let known: Set<UInt16> = [0x0f02, 0x0d02, 0x0102, 0x00f2, 0x00d2]
        return features[0x66]?.contains(where: known.contains) == true
    }
    public init(_ text: String) throws {
        let tokens = text.replacingOccurrences(of: "(", with: " ( ")
            .replacingOccurrences(of: ")", with: " ) ").split(whereSeparator: \.isWhitespace).map(String.init)
        guard let start = tokens.firstIndex(where: { $0.lowercased() == "vcp" }),
              start + 1 < tokens.count, tokens[start+1] == "(" else {
            throw DellError.malformed("Capabilities contain no VCP section.")
        }
        var result: [UInt8: [UInt16]] = [:], i = start + 2
        while i < tokens.count, tokens[i] != ")" {
            guard let code = UInt8(tokens[i], radix: 16) else {
                throw DellError.malformed("Invalid capability code.")
            }
            i += 1
            var values: [UInt16] = []
            if i < tokens.count, tokens[i] == "(" {
                i += 1
                while i < tokens.count, tokens[i] != ")" {
                    guard let value = UInt16(tokens[i], radix: 16) else {
                        throw DellError.malformed("Invalid capability value.")
                    }
                    values.append(value)
                    i += 1
                }
                guard i < tokens.count else { throw DellError.malformed("Unclosed VCP values.") }
                i += 1
            }
            result[code] = values
        }
        guard i < tokens.count else { throw DellError.malformed("Unclosed VCP section.") }
        features = result
    }
}

public enum InputSource {
    public static let names: [UInt16: String] = [
        0x01: "vga", 0x03: "dvi1", 0x04: "dvi2", 0x0f: "dp1", 0x10: "dp2",
        0x11: "hdmi1", 0x12: "hdmi2", 0x19: "thunderbolt", 0x1b: "usbc"
    ]
    public static func name(_ value: UInt16) -> String { names[value] ?? String(format: "0x%02X", value) }
    public static func parse(_ text: String) throws -> UInt16 {
        let text = text.lowercased()
        if let item = names.first(where: { $0.value == text }) { return item.key }
        if text.hasPrefix("0x"), let value = UInt16(text.dropFirst(2), radix: 16) { return value }
        throw DellError.invalid("Unknown input '\(text)'. Use inputs to list supported names.")
    }
}
