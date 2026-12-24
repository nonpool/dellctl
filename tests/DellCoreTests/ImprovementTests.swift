import Foundation
import Testing
@testable import DellCore

struct ImprovementTests {
    @Test func levelStepsAndClamps() throws {
        #expect(try LevelAdjustment.relative(current: 50, maximum: 100, delta: 5) == 55)
        #expect(try LevelAdjustment.relative(current: 50, maximum: 100, delta: -5) == 45)
        #expect(try LevelAdjustment.relative(current: 98, maximum: 100, delta: 5) == 100)
        #expect(try LevelAdjustment.relative(current: 2, maximum: 100, delta: -5) == 0)
        #expect(try LevelAdjustment.relative(current: 0, maximum: 100, delta: -5) == 0)
        #expect(try LevelAdjustment.relative(current: 100, maximum: 100, delta: 5) == 100)
    }

    @Test func nonPercentHardwareRange() throws {
        #expect(try LevelAdjustment.relative(current: 101, maximum: 255, delta: 5) == 114)
        #expect(try LevelAdjustment.relative(current: 114, maximum: 255, delta: -5) == 101)
        #expect(try LevelAdjustment.relative(current: 3, maximum: 10, delta: 1) == 4)
        #expect(try LevelAdjustment.absolute(percent: 50, maximum: 255) == 128)
        #expect(try LevelAdjustment.relative(current: 65530, maximum: 65535, delta: 100) == 65535)
        #expect(try LevelAdjustment.relative(current: 65530, maximum: 65535, delta: -100) == 0)
    }

    @Test func invalidAdjustmentFailsClosed() {
        for delta in [Int.min, -101, 0, 101, Int.max] {
            #expect(throws: (any Error).self) { try LevelAdjustment.relative(current: 50, maximum: 100, delta: delta) }
        }
        #expect(throws: (any Error).self) { try LevelAdjustment.relative(current: 0, maximum: 0, delta: 1) }
        #expect(throws: (any Error).self) { try LevelAdjustment.relative(current: 101, maximum: 100, delta: -1) }
        #expect(throws: (any Error).self) { try LevelAdjustment.absolute(percent: 101, maximum: 100) }
        #expect(throws: (any Error).self) { try LevelAdjustment.absolute(percent: 1, maximum: 0) }
    }

    @Test func cacheRoundTripExpiryAndIdentity() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let cache = CapabilityCache(directory: directory)
        let context = CapabilityContext(edidDigest: "test-edid", registryID: 123, bootSession: "boot-1")
        let now = Date(timeIntervalSince1970: 1_000_000)
        let text = "(vcp(10 12 60(19 0F 11) 66(00F2)))"
        #expect(cache.load(context, now: now) == nil)
        try cache.store(text, context: context, now: now)
        #expect(cache.load(context, now: now) == text)
        #expect(cache.load(context, now: now.addingTimeInterval(cache.lifetime - 1)) == text)
        #expect(cache.load(context, now: now.addingTimeInterval(cache.lifetime)) == nil)
        #expect(cache.load(context, now: now.addingTimeInterval(-1)) == nil)
        #expect(cache.load(CapabilityContext(edidDigest: "other", registryID: 123, bootSession: "boot-1"), now: now) == nil)
        #expect(cache.load(CapabilityContext(edidDigest: "test-edid", registryID: 124, bootSession: "boot-1"), now: now) == nil)
        #expect(cache.load(CapabilityContext(edidDigest: "test-edid", registryID: 123, bootSession: "boot-2"), now: now) == nil)
        cache.invalidate(context)
        #expect(cache.load(context, now: now) == nil)
    }

    @Test func corruptCacheIsMissNotFailure() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let cache = CapabilityCache(directory: directory)
        let context = CapabilityContext(edidDigest: "../serial", registryID: 123, bootSession: "boot")
        let now = Date()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try Data("not JSON".utf8).write(to: cache.file(for: context))
        #expect(cache.load(context, now: now) == nil)
        for (version, text) in [(2, "(vcp(10))"), (1, "(vcp(XX))"), (1, String(repeating: "x", count: 8192))] {
            let entry = CapabilityCache.Entry(version: version, context: context, storedAt: now, text: text)
            try JSONEncoder().encode(entry).write(to: cache.file(for: context))
            #expect(cache.load(context, now: now) == nil)
        }
        #expect(throws: (any Error).self) { try cache.store("(vcp(XX))", context: context) }
        #expect(cache.file(for: context).deletingLastPathComponent().standardizedFileURL == directory.standardizedFileURL)
        let noBoot = CapabilityContext(edidDigest: "no-boot", registryID: 123, bootSession: "")
        try cache.store("(vcp(10))", context: noBoot)
        #expect(cache.load(noBoot) == nil)
    }
}
