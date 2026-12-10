import Foundation
import Testing

@testable import WorkspaceUI

struct WheelGlideTests {
    private let refresh = 1.0 / 60
    private var glide = WheelGlide()

    /// Runs the glide a frame per refresh from `start` until it ends, returning each
    /// frame's rows.
    private mutating func frames(from start: TimeInterval = 0) -> [Double] {
        var steps: [Double] = []
        var time = start
        while glide.isGliding, steps.count < 1000 {
            time += refresh
            steps.append(glide.rows(forFrameAt: time, refresh: refresh))
        }
        return steps
    }

    @Test mutating func `a notch glides its rows, starting gently and settling`() throws {
        glide.add(3)
        let steps = frames()

        #expect(abs(steps.reduce(0, +) - 3) < 1e-9)
        #expect(Double(steps.count) * refresh < 10 / WheelGlide.stiffness, "settles")
        let first = try #require(steps.first)
        let fastest = try #require(steps.max())
        #expect(first < 0.5, "the first frame barely moves")
        #expect(fastest > first, "it picks up speed")
        let peak = try #require(steps.firstIndex(of: fastest))
        let settling = steps[peak...].dropLast()
        #expect(zip(settling, settling.dropFirst()).allSatisfy { $0 >= $1 }, "then slows")
        #expect(steps.allSatisfy { $0 > 0 }, "never overshoots")
    }

    @Test mutating func `a notch mid-glide adds to what's left`() {
        glide.add(3)
        let early = glide.rows(forFrameAt: refresh, refresh: refresh)
        glide.add(3)
        let rest = frames(from: refresh)

        #expect(abs(early + rest.reduce(0, +) - 6) < 1e-9)
        #expect(rest[0] > early, "it speeds up")
    }

    @Test mutating func `it moves by time, not by frame count`() {
        glide.add(3)
        _ = glide.rows(forFrameAt: refresh, refresh: refresh)
        // A frame that came two refreshes later moves about as far as two would have.
        var twoFrames = glide
        let a = twoFrames.rows(forFrameAt: 2 * refresh, refresh: refresh)
        let b = twoFrames.rows(forFrameAt: 3 * refresh, refresh: refresh)
        let late = glide.rows(forFrameAt: 3 * refresh, refresh: refresh)

        #expect(abs(late - (a + b)) < 1e-9)
    }

    @Test mutating func `both directions, and stopping ends it at once`() {
        glide.add(-2)
        let back = frames()
        #expect(abs(back.reduce(0, +) + 2) < 1e-9)

        glide.add(5)
        _ = glide.rows(forFrameAt: 10, refresh: refresh)
        glide.stop()
        #expect(!glide.isGliding)
        #expect(glide.rows(forFrameAt: 10 + refresh, refresh: refresh) == 0)
    }
}
