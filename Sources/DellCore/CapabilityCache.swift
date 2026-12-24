import Foundation
import CryptoKit

struct CapabilityContext: Codable, Equatable {
    let edidDigest: String
    let registryID: UInt64
    let bootSession: String
}

struct CapabilityCache {
    struct Entry: Codable {
        let version: Int
        let context: CapabilityContext
        let storedAt: Date
        let text: String
    }

    let directory: URL
    let lifetime: TimeInterval = 24 * 60 * 60

    init(directory: URL? = nil) {
        self.directory = directory ?? FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".cache/dellctl/capabilities")
    }

    static func digest(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    func file(for context: CapabilityContext) -> URL {
        directory.appendingPathComponent(Self.digest(Data(context.edidDigest.utf8)) + ".json")
    }

    func load(_ context: CapabilityContext, now: Date = Date()) -> String? {
        guard !context.bootSession.isEmpty,
              let data = try? Data(contentsOf: file(for: context)), data.count <= 32_768,
              let entry = try? JSONDecoder().decode(Entry.self, from: data),
              entry.version == 1, entry.context == context,
              now >= entry.storedAt, now.timeIntervalSince(entry.storedAt) < lifetime,
              entry.text.utf8.count < 8192, (try? Capabilities(entry.text)) != nil else { return nil }
        return entry.text
    }

    func store(_ text: String, context: CapabilityContext, now: Date = Date()) throws {
        guard !context.bootSession.isEmpty, text.utf8.count < 8192 else { return }
        _ = try Capabilities(text)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let entry = Entry(version: 1, context: context, storedAt: now, text: text)
        try JSONEncoder().encode(entry).write(to: file(for: context), options: .atomic)
    }

    func invalidate(_ context: CapabilityContext) {
        try? FileManager.default.removeItem(at: file(for: context))
    }
}

public struct CapabilitySnapshot {
    public let capabilities: Capabilities
    public let source: String
}
