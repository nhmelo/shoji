import Foundation

/// Eases mouse wheel scrolling. A wheel reports whole lines a notch at a time; moved at
/// once, the view would jump. Instead the view follows a critically damped spring toward
/// where the notches say it should be: it starts gently, picks up speed, and settles
/// without overshooting. A notch that arrives mid-glide moves the target and keeps the
/// current speed, so a spin of the wheel is one continuous motion.
struct WheelGlide {
    /// The spring's stiffness, as an angular frequency in radians per second. A notch
    /// is 95% scrolled after about 4.7 / `stiffness` seconds (about 0.36 s).
    static let stiffness = 13.0

    /// A glide this close to its target, and this slow, ends there.
    static let finishingRows = 0.01
    static let finishingSpeed = 0.5

    /// The rows still to scroll: positive goes back toward older rows.
    private(set) var remaining = 0.0

    /// How fast the rows left are being scrolled, in rows per second.
    private var speed = 0.0

    /// When the last frame of the glide is shown, or `nil` before its first.
    private var lastFrame: TimeInterval?

    /// Whether there are rows left to scroll.
    var isGliding: Bool { remaining != 0 }

    /// Adds a notch's `rows` to the glide.
    mutating func add(_ rows: Double) {
        remaining += rows
    }

    /// Ends the glide where it is.
    mutating func stop() {
        remaining = 0
        speed = 0
        lastFrame = nil
    }

    /// The rows to scroll for the frame shown at `time`. The glide's first frame moves
    /// as if one `refresh` interval had passed.
    mutating func rows(forFrameAt time: TimeInterval, refresh: TimeInterval) -> Double {
        guard isGliding else { return 0 }
        let elapsed = lastFrame.map { max(0, time - $0) } ?? refresh
        lastFrame = time
        // The critically damped spring's exact solution, so the motion depends on time
        // alone, not on how the frames fall. `left` is the distance still to go and
        // `speed` how fast it shrinks.
        let omega = Self.stiffness
        let decay = exp(-omega * elapsed)
        let velocity = -speed
        let carried = velocity + omega * remaining
        let left = (remaining + carried * elapsed) * decay
        speed = -(velocity - omega * carried * elapsed) * decay
        if abs(left) < Self.finishingRows, abs(speed) < Self.finishingSpeed {
            let step = remaining
            stop()
            return step
        }
        let step = remaining - left
        remaining = left
        return step
    }
}
