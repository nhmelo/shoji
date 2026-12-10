import Metal

// The per-instance data the shaders read. Each struct mirrors the one of the same name in
// Shaders/Terminal.metal byte for byte; FrameInstancesTests checks the sizes. Positions
// are device pixels from the drawable's top left, y down.

/// Per-frame values for every draw call.
struct FrameUniforms {
    /// The drawable's size in pixels.
    var viewportSize: SIMD2<Float>
    /// How far the content is moved up, in pixels.
    var scrollOffset: Float
    /// Fills the struct to the Metal one's 16 bytes, so copying a value of it as that
    /// many bytes reads only its own memory.
    private let padding: Float = 0
}

/// A solid rectangle: a cell background, the cursor, an underline or a strikethrough.
struct RectInstance {
    var x: Float
    var y: Float
    var width: Float
    var height: Float
    var color: PackedColor
}

/// A glyph copied from the atlas.
struct GlyphInstance {
    var x: Float
    var y: Float
    var atlasX: UInt16
    var atlasY: UInt16
    var width: UInt16
    var height: UInt16
    /// The tint for a coverage glyph; ignored for a color glyph.
    var color: PackedColor
    /// A ``GlyphAtlasKind`` raw value. (A Swift enum is stored as its case tag, not its
    /// raw value, so it can't be shared with the shaders directly.)
    var atlas: UInt32
}

/// Which atlas texture a glyph is in. Matches `GlyphAtlasKind` in the shaders.
enum GlyphAtlasKind: UInt32 {
    /// One coverage byte per pixel, tinted with the cell's foreground color.
    case coverage = 0
    /// Premultiplied BGRA, drawn as is (emoji).
    case color = 1
}

/// An opaque color packed as the shaders read it: RGBA, red in the lowest byte.
struct PackedColor {
    var rawValue: UInt32

    init(_ color: RGBColor) {
        rawValue =
            UInt32(color.red) | UInt32(color.green) << 8 | UInt32(color.blue) << 16 | 0xFF << 24
    }
}

/// A Metal buffer of instances that the CPU fills and the GPU then reads.
///
/// Appending never allocates; capacity only changes in ``reserve(_:device:)``, which a
/// frame calls once before filling the buffer.
struct InstanceBuffer<Instance> {
    /// The buffer to bind for drawing.
    private(set) var buffer: any MTLBuffer
    /// The number of instances written since the last ``reserve(_:device:)``.
    private(set) var count = 0
    private var capacity: Int
    private var base: UnsafeMutableRawPointer

    init(capacity: Int, device: any MTLDevice) {
        guard
            let buffer = device.makeBuffer(
                length: max(1, capacity) * MemoryLayout<Instance>.stride,
                options: [.storageModeShared, .cpuCacheModeWriteCombined]
            )
        else {
            preconditionFailure("couldn't allocate a \(capacity)-instance buffer")
        }
        self.buffer = buffer
        self.capacity = capacity
        self.base = buffer.contents()
    }

    /// Empties the buffer and makes room for at least `capacity` instances, replacing the
    /// Metal buffer only when it's too small.
    ///
    /// The caller must ensure the GPU has finished reading the buffer.
    mutating func reserve(_ capacity: Int, device: any MTLDevice) {
        if capacity > self.capacity {
            self = InstanceBuffer(capacity: capacity, device: device)
        }
        count = 0
    }

    /// Appends one instance. There must be room for it.
    mutating func append(_ instance: Instance) {
        precondition(count < capacity, "an instance buffer was filled past its capacity")
        // Safe: `base` points into `buffer`, which this value keeps alive, and the
        // precondition keeps the write inside the buffer's `capacity` instances. The GPU
        // isn't reading the buffer: the caller reserved it only after its last frame finished.
        base.storeBytes(
            of: instance,
            toByteOffset: count * MemoryLayout<Instance>.stride,
            as: Instance.self
        )
        count += 1
    }
}
