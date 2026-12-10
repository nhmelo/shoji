import os

/// Signposts for input as it travels to the screen, so Instruments traces show each scroll
/// event and when the view's new position reaches the renderer.
let inputSignposter = OSSignposter(subsystem: "io.shoji.app", category: "input")
