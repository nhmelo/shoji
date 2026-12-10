import Metal

/// Every glyph drawn so far with one ``TerminalFont``, rasterized once into two textures:
/// one of coverage for ordinary text, one of color for emoji.
///
/// A glyph is rasterized the first time a frame asks for it. Its pixels reach the GPU
/// through ``encodeUploads(into:)``, which the same frame encodes before drawing, so new
/// glyphs never race with frames the GPU is still drawing. Each texture starts small and
/// doubles when full, up to a limit; past that, the atlas reports ``isFull`` and the owner
/// replaces it with a fresh one before building its next frame. A glyph too large for even
/// an empty texture of the largest size is never drawn, and doesn't make the atlas full.
final class GlyphAtlas {
    /// The font every glyph here is drawn with.
    let font: TerminalFont

    private var coverage: AtlasTexture
    private var color: AtlasTexture
    private var glyphs: [GlyphKey: AtlasGlyph] = [:]
    private let maximumSize: Int

    /// Whether a glyph didn't fit even at the largest texture size, and so wasn't drawn.
    private(set) var isFull = false

    /// Creates an empty atlas.
    ///
    /// - Parameters:
    ///   - font: The font every glyph is drawn with.
    ///   - device: The GPU that owns the textures.
    ///   - maximumSize: The largest width and height each texture may grow to.
    init(font: TerminalFont, device: any MTLDevice, maximumSize: Int = 8192) {
        self.font = font
        self.maximumSize = maximumSize
        coverage = AtlasTexture(
            kind: .coverage, size: 512, maximumSize: maximumSize, device: device)
        color = AtlasTexture(kind: .color, size: 256, maximumSize: maximumSize, device: device)
    }

    /// The texture holding coverage glyphs.
    var coverageTexture: any MTLTexture { coverage.texture }

    /// The texture holding color glyphs.
    var colorTexture: any MTLTexture { color.texture }

    /// Returns where `character`, drawn in `style`'s variant, is in the atlas, rasterizing
    /// it on first use.
    ///
    /// - Returns: The glyph, or `nil` when there's nothing to draw: the glyph has no ink,
    ///   is too large for any texture, or the atlas is full.
    func glyph(for character: Character, style: CellStyle, isWide: Bool) -> AtlasGlyph? {
        let key = GlyphKey(character: character, style: style, isWide: isWide)
        if let glyph = glyphs[key] {
            return glyph.isEmpty ? nil : glyph
        }
        let bitmap = font.rasterize(character, style: style, isWide: isWide)
        // A fresh atlas wouldn't fit one too large either, so it's drawn as nothing rather
        // than replacing the atlas over and over.
        guard bitmap.width > 0, bitmap.width <= maximumSize, bitmap.height <= maximumSize else {
            glyphs[key] = .empty
            return nil
        }
        let origin: (x: Int, y: Int)?
        switch bitmap.kind {
        case .coverage: origin = coverage.insert(bitmap)
        case .color: origin = color.insert(bitmap)
        }
        guard let origin else {
            isFull = true
            return nil
        }
        let glyph = AtlasGlyph(bitmap: bitmap, atlasX: origin.x, atlasY: origin.y)
        glyphs[key] = glyph
        return glyph
    }

    /// Encodes copying every glyph rasterized since the last call into the textures.
    ///
    /// Call it once per frame, before encoding draws that use the glyphs.
    func encodeUploads(into commandBuffer: any MTLCommandBuffer) {
        guard coverage.hasPendingUploads || color.hasPendingUploads else { return }
        guard let blit = commandBuffer.makeBlitCommandEncoder() else {
            preconditionFailure("couldn't create a blit encoder for glyph uploads")
        }
        coverage.encodeUploads(into: blit)
        color.encodeUploads(into: blit)
        blit.endEncoding()
    }
}

/// Where a glyph is in the atlas, and where to draw it relative to its cell.
struct AtlasGlyph {
    /// The texture it's in.
    let kind: GlyphAtlasKind
    /// Its left edge in the texture.
    let atlasX: UInt16
    /// Its top edge in the texture.
    let atlasY: UInt16
    /// Its width in pixels; 0 for a glyph with no ink.
    let width: UInt16
    /// Its height in pixels.
    let height: UInt16
    /// The distance from the cell's left edge to the glyph's, rightward.
    let left: Int16
    /// The distance from the cell's top edge to the glyph's, downward.
    let top: Int16

    /// The entry for a glyph with nothing to draw.
    static let empty = AtlasGlyph(kind: .coverage, x: 0, y: 0, width: 0, height: 0, left: 0, top: 0)

    var isEmpty: Bool { width == 0 }

    init(bitmap: GlyphBitmap, atlasX: Int, atlasY: Int) {
        self.init(
            kind: bitmap.kind,
            x: atlasX,
            y: atlasY,
            width: bitmap.width,
            height: bitmap.height,
            left: bitmap.left,
            top: bitmap.top
        )
    }

    private init(
        kind: GlyphAtlasKind, x: Int, y: Int, width: Int, height: Int, left: Int, top: Int
    ) {
        self.kind = kind
        // The atlas is at most 8192 pixels wide and glyphs are cell-sized, so these
        // conversions only trap on a broken invariant.
        atlasX = UInt16(x)
        atlasY = UInt16(y)
        self.width = UInt16(width)
        self.height = UInt16(height)
        self.left = Int16(left)
        self.top = Int16(top)
    }
}

/// What identifies a glyph within one font and scale.
private struct GlyphKey: Hashable {
    let character: Character
    /// The bold and italic bits of the style, and whether the glyph spans two cells.
    let variant: UInt8

    init(character: Character, style: CellStyle, isWide: Bool) {
        self.character = character
        let variantBits = style.intersection([.bold, .italic]).rawValue
        variant = variantBits | (isWide ? 0x80 : 0)
    }
}

/// One atlas texture, the space used in it, and the glyphs waiting to be copied into it.
private struct AtlasTexture {
    private(set) var texture: any MTLTexture
    private let kind: GlyphAtlasKind
    private let maximumSize: Int
    private let device: any MTLDevice
    private var packer: ShelfPacker
    /// The texture this one replaced since the last upload, and its size: its contents
    /// still have to be copied over.
    private var pendingCopy: (texture: any MTLTexture, size: Int)?
    private var pendingUploads: [(x: Int, y: Int, bitmap: GlyphBitmap)] = []

    init(kind: GlyphAtlasKind, size: Int, maximumSize: Int, device: any MTLDevice) {
        let size = min(size, maximumSize)
        self.kind = kind
        self.maximumSize = maximumSize
        self.device = device
        texture = Self.makeTexture(kind: kind, size: size, device: device)
        packer = ShelfPacker(size: size)
    }

    var hasPendingUploads: Bool { !pendingUploads.isEmpty }

    /// Reserves space for `bitmap`, growing the texture if needed, and queues its upload.
    ///
    /// - Returns: The bitmap's top left in the texture, or `nil` if it doesn't fit even at
    ///   the maximum size.
    mutating func insert(_ bitmap: GlyphBitmap) -> (x: Int, y: Int)? {
        while true {
            if let origin = packer.insert(width: bitmap.width, height: bitmap.height) {
                pendingUploads.append((origin.x, origin.y, bitmap))
                return origin
            }
            guard packer.size < maximumSize else { return nil }
            grow(to: min(packer.size * 2, maximumSize))
        }
    }

    /// Encodes the copies that bring the texture up to date: the previous texture's
    /// contents after a growth, then the new glyphs.
    mutating func encodeUploads(into blit: any MTLBlitCommandEncoder) {
        if let (previous, size) = pendingCopy {
            blit.copy(
                from: previous, sourceSlice: 0, sourceLevel: 0,
                sourceOrigin: MTLOrigin(x: 0, y: 0, z: 0),
                sourceSize: MTLSize(width: size, height: size, depth: 1),
                to: texture, destinationSlice: 0, destinationLevel: 0,
                destinationOrigin: MTLOrigin(x: 0, y: 0, z: 0)
            )
            pendingCopy = nil
        }
        guard !pendingUploads.isEmpty else { return }

        // Pack every pending bitmap into one staging buffer, each at an offset aligned for
        // the blit.
        var offsets: [Int] = []
        var length = 0
        for upload in pendingUploads {
            offsets.append(length)
            length += (upload.bitmap.pixels.count + 15) & ~15
        }
        guard let staging = device.makeBuffer(length: length, options: .storageModeShared) else {
            preconditionFailure("couldn't allocate \(length) bytes to upload glyphs")
        }
        for (upload, offset) in zip(pendingUploads, offsets) {
            upload.bitmap.pixels.withUnsafeBytes { pixels in
                // Safe: `offsets` were laid out above so that each bitmap's bytes fit in
                // `staging` without overlapping, and the buffer is new, so the GPU isn't
                // reading it.
                UnsafeMutableRawBufferPointer(
                    start: staging.contents().advanced(by: offset), count: pixels.count
                ).copyMemory(from: pixels)
            }
            blit.copy(
                from: staging, sourceOffset: offset,
                sourceBytesPerRow: upload.bitmap.width * kind.bytesPerPixel,
                sourceBytesPerImage: upload.bitmap.pixels.count,
                sourceSize: MTLSize(
                    width: upload.bitmap.width, height: upload.bitmap.height, depth: 1),
                to: texture, destinationSlice: 0, destinationLevel: 0,
                destinationOrigin: MTLOrigin(x: upload.x, y: upload.y, z: 0)
            )
        }
        pendingUploads.removeAll(keepingCapacity: true)
    }

    /// Replaces the texture with a larger one. Space already used keeps its place, so
    /// glyphs already handed out stay valid.
    private mutating func grow(to size: Int) {
        if pendingCopy == nil {
            pendingCopy = (texture, packer.size)
        }
        texture = Self.makeTexture(kind: kind, size: size, device: device)
        packer.grow(to: size)
    }

    private static func makeTexture(
        kind: GlyphAtlasKind, size: Int, device: any MTLDevice
    ) -> any MTLTexture {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: kind.pixelFormat, width: size, height: size, mipmapped: false
        )
        descriptor.usage = .shaderRead
        descriptor.storageMode = .private
        guard let texture = device.makeTexture(descriptor: descriptor) else {
            preconditionFailure("couldn't allocate a \(size)×\(size) glyph atlas texture")
        }
        return texture
    }
}

/// Packs rectangles into a square, left to right in shelves stacked top to bottom.
///
/// Glyphs of one font have similar heights, so shelves waste little space, and the square
/// can grow without moving anything already placed.
struct ShelfPacker {
    /// The square's width and height.
    private(set) var size: Int
    private var shelves: [(y: Int, height: Int, usedWidth: Int)] = []
    private var usedHeight = 0

    init(size: Int) {
        self.size = size
    }

    /// Places a `width` × `height` rectangle.
    ///
    /// - Returns: Its top left, or `nil` if there's no room.
    mutating func insert(width: Int, height: Int) -> (x: Int, y: Int)? {
        guard width <= size else { return nil }
        // The first shelf tall enough, but not wastefully so, with room left.
        for index in shelves.indices {
            let shelf = shelves[index]
            if height <= shelf.height, height * 4 >= shelf.height * 3,
                shelf.usedWidth + width <= size
            {
                shelves[index].usedWidth += width
                return (shelf.usedWidth, shelf.y)
            }
        }
        guard usedHeight + height <= size else { return nil }
        shelves.append((usedHeight, height, width))
        usedHeight += height
        return (0, usedHeight - height)
    }

    /// Enlarges the square to `size`. Existing shelves extend to the new width.
    mutating func grow(to size: Int) {
        precondition(size >= self.size, "a shelf packer only grows")
        self.size = size
    }
}
