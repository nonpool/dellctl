import Foundation

public enum LevelAdjustment {
    public static func absolute(percent: Int, maximum: UInt16) throws -> UInt16 {
        guard (0...100).contains(percent) else { throw DellError.invalid("Level must be 0...100.") }
        guard maximum > 0 else { throw DellError.malformed("Display reported zero maximum.") }
        return UInt16((Int(maximum) * percent + 50) / 100)
    }

    public static func relative(current: UInt16, maximum: UInt16, delta: Int) throws -> UInt16 {
        guard (-100...100).contains(delta), delta != 0 else {
            throw DellError.invalid("Adjustment must be 1...100 percentage points.")
        }
        guard maximum > 0, current <= maximum else {
            throw DellError.malformed("Invalid display level range; refusing relative adjustment.")
        }
        // Apply the percentage-point change to the raw reading without rounding it to a percent first.
        let step = max(1, (Int(maximum) * abs(delta) + 50) / 100)
        let value = Int(current) + (delta > 0 ? step : -step)
        return UInt16(min(Int(maximum), max(0, value)))
    }
}
