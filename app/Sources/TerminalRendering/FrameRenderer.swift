import CoreText
import Dispatch
import Metal
import os

/// Signposts for the frame phases, so Instruments traces show where frame time goes.
let renderSignposter = OSSignposter(subsystem: "io.shoji.app", category: "render")

/// Draws a ``ScreenSnapshot`` into any texture: the core of ``SurfaceRenderer``, without
/// the layer and display link, so tests can render offscreen.
///
/// The content is drawn in three instanced draw calls: cell backgrounds and a block
/// cursor, then glyphs, then underlines, strikethroughs and the other cursor shapes.
/// Instance data is rebuilt only when the content, the scale or the atlas changes; a frame
/// that only scrolls redraws the last instances with a new offset.
///
/// Instance data lives in a ring of ``slotCount`` slots, so the CPU builds a frame while
/// the GPU draws earlier ones. Each frame holds a slot until the GPU finishes it; when all
/// are held, ``encodeFrame(scrollOffset:into:)`` returns `nil` rather than wait.
///
/// Not thread-safe: use it from one thread (``SurfaceRenderer`` uses the main thread).
final class FrameRenderer {
    /// The pixel format of every texture frames are drawn into.
    static let pixelFormat = MTLPixelFormat.bgra8Unorm

    /// The number of frames the GPU may be drawing at once.
    static let slotCount = 3

    /// The number of device pixels per point the content is drawn at.
    private(set) var scale: Double

    private let device: any MTLDevice
    private let commandQueue: any MTLCommandQueue
    private let rectPipeline: any MTLRenderPipelineState
    private let glyphPipeline: any MTLRenderPipelineState
    private let maximumAtlasSize: Int
    private var atlas: GlyphAtlas

    private var content: ScreenSnapshot?
    private var isContentBuilt = false
    private var slots: [FrameSlot]
    /// The slot holding the instances of the content as last built.
    private var builtSlot = 0

    /// One permit per slot: a frame takes one when it's encoded, and gets it back when the
    /// GPU completes it. A frame that rebuilds writes the slot after the last built one,
    /// which only frames older than the last two builds read. Frames on one queue complete
    /// in order, and holding a permit leaves at most two other frames in flight, the two
    /// newest, so those older frames have finished.
    private let slotPermits = DispatchSemaphore(value: FrameRenderer.slotCount)
    /// Returns a frame's permit. Made once, so encoding a frame doesn't allocate a block.
    private let returnSlotPermit: MTLCommandBufferHandler
    private let renderPass = MTLRenderPassDescriptor()

    /// Creates a renderer.
    ///
    /// - Parameters:
    ///   - device: The GPU to draw with.
    ///   - shaderLibrary: The library compiled from `Shaders/` (`default.metallib`).
    ///   - font: The font to draw text in, at its point size.
    ///   - scale: The number of device pixels per point.
    ///   - maximumAtlasSize: The largest width and height an atlas texture grows to.
    /// - Throws: If the shaders can't be built into pipelines for this device.
    init(
        device: any MTLDevice,
        shaderLibrary: any MTLLibrary,
        font: CTFont,
        scale: Double,
        maximumAtlasSize: Int = 8192
    ) throws {
        guard let commandQueue = device.makeCommandQueue() else {
            preconditionFailure("couldn't create a Metal command queue")
        }
        self.device = device
        self.commandQueue = commandQueue
        self.scale = scale
        self.maximumAtlasSize = maximumAtlasSize
        rectPipeline = try Self.makePipeline(
            device: device, library: shaderLibrary, vertex: "rectVertex", fragment: "rectFragment"
        )
        glyphPipeline = try Self.makePipeline(
            device: device, library: shaderLibrary, vertex: "glyphVertex", fragment: "glyphFragment"
        )
        atlas = GlyphAtlas(
            font: TerminalFont(font, scale: scale), device: device, maximumSize: maximumAtlasSize
        )
        slots = (0..<Self.slotCount).map { _ in FrameSlot(device: device) }
        let permits = slotPermits
        returnSlotPermit = { _ in permits.signal() }
    }

    /// Replaces the content drawn from the next frame on.
    func show(_ snapshot: ScreenSnapshot) {
        content = snapshot
        isContentBuilt = false
        // A full atlas is replaced between contents rather than after every frame, so a
        // screen that alone overflows it draws with some glyphs missing instead of
        // rebuilding forever.
        if atlas.isFull {
            replaceAtlas(font: atlas.font)
        }
    }

    /// Changes the number of device pixels per point. Every glyph is drawn again at the
    /// new scale.
    /// The font frames are drawn in, at the current scale.
    var font: TerminalFont { atlas.font }

    func setScale(_ scale: Double) {
        guard scale != self.scale else { return }
        self.scale = scale
        replaceAtlas(font: atlas.font.scaled(to: scale))
    }

    /// Encodes a frame of the content into `target`, a texture in ``pixelFormat``.
    ///
    /// The caller adds anything else the frame needs (presenting a drawable) and must
    /// commit the returned command buffer: the frame's slot is held until it completes.
    ///
    /// - Parameters:
    ///   - scrollOffset: How far the content is moved up, in points.
    ///   - target: The texture to draw into.
    /// - Returns: The frame's command buffer, or `nil` if the GPU is still drawing every
    ///   slot; try again at the next display refresh.
    func encodeFrame(scrollOffset: Double, into target: any MTLTexture) -> (any MTLCommandBuffer)? {
        guard let content else {
            preconditionFailure("a frame was requested before there was content to draw")
        }
        guard slotPermits.wait(timeout: .now()) == .success else { return nil }
        guard let commandBuffer = commandQueue.makeCommandBuffer() else {
            preconditionFailure("couldn't create a Metal command buffer")
        }
        commandBuffer.addCompletedHandler(returnSlotPermit)

        if !isContentBuilt {
            let interval = renderSignposter.beginInterval("Build")
            builtSlot = (builtSlot + 1) % Self.slotCount
            slots[builtSlot].build(content, atlas: atlas, device: device)
            isContentBuilt = true
            renderSignposter.endInterval("Build", interval)
        }

        let interval = renderSignposter.beginInterval("Encode")
        atlas.encodeUploads(into: commandBuffer)
        encodeDraws(
            slots[builtSlot], scrollOffset: scrollOffset, target: target, into: commandBuffer
        )
        renderSignposter.endInterval("Encode", interval)
        return commandBuffer
    }

    private func encodeDraws(
        _ slot: FrameSlot,
        scrollOffset: Double,
        target: any MTLTexture,
        into commandBuffer: any MTLCommandBuffer
    ) {
        // Metal always provides color attachment 0.
        let attachment: MTLRenderPassColorAttachmentDescriptor = renderPass.colorAttachments[0]
        attachment.texture = target
        attachment.loadAction = .clear
        attachment.storeAction = .store
        attachment.clearColor = slot.clearColor
        guard let encoder = commandBuffer.makeRenderCommandEncoder(descriptor: renderPass) else {
            preconditionFailure("couldn't create a render command encoder")
        }
        // Don't keep the target alive until the next frame.
        attachment.texture = nil

        var uniforms = FrameUniforms(
            viewportSize: SIMD2(Float(target.width), Float(target.height)),
            scrollOffset: Float(scrollOffset * scale)
        )
        encoder.setVertexBytes(&uniforms, length: MemoryLayout<FrameUniforms>.stride, index: 0)

        encoder.setRenderPipelineState(rectPipeline)
        Self.drawQuads(slot.backgrounds, with: encoder)
        encoder.setRenderPipelineState(glyphPipeline)
        encoder.setFragmentTexture(atlas.coverageTexture, index: 0)
        encoder.setFragmentTexture(atlas.colorTexture, index: 1)
        Self.drawQuads(slot.glyphs, with: encoder)
        encoder.setRenderPipelineState(rectPipeline)
        Self.drawQuads(slot.decorations, with: encoder)
        encoder.endEncoding()
    }

    /// Draws one quad per instance in `instances`, with the current pipeline.
    private static func drawQuads<Instance>(
        _ instances: InstanceBuffer<Instance>, with encoder: any MTLRenderCommandEncoder
    ) {
        guard instances.count > 0 else { return }
        encoder.setVertexBuffer(instances.buffer, offset: 0, index: 1)
        encoder.drawPrimitives(
            type: .triangleStrip, vertexStart: 0, vertexCount: 4, instanceCount: instances.count
        )
    }

    /// Replaces the atlas with an empty one for `font`, so every glyph is drawn again.
    private func replaceAtlas(font: TerminalFont) {
        atlas = GlyphAtlas(font: font, device: device, maximumSize: maximumAtlasSize)
        isContentBuilt = false
    }

    private static func makePipeline(
        device: any MTLDevice, library: any MTLLibrary, vertex: String, fragment: String
    ) throws -> any MTLRenderPipelineState {
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = library.makeFunction(name: vertex)
        descriptor.fragmentFunction = library.makeFunction(name: fragment)
        // Metal always provides color attachment 0.
        let attachment: MTLRenderPipelineColorAttachmentDescriptor = descriptor.colorAttachments[0]
        attachment.pixelFormat = pixelFormat
        // Rectangles are opaque; glyphs are premultiplied.
        attachment.isBlendingEnabled = true
        attachment.sourceRGBBlendFactor = .one
        attachment.sourceAlphaBlendFactor = .one
        attachment.destinationRGBBlendFactor = .oneMinusSourceAlpha
        attachment.destinationAlphaBlendFactor = .oneMinusSourceAlpha
        return try device.makeRenderPipelineState(descriptor: descriptor)
    }
}

/// One slot of the ring: the instance data for one build of the content.
private struct FrameSlot {
    var backgrounds: InstanceBuffer<RectInstance>
    var glyphs: InstanceBuffer<GlyphInstance>
    var decorations: InstanceBuffer<RectInstance>
    var clearColor = MTLClearColor()

    init(device: any MTLDevice) {
        backgrounds = InstanceBuffer(capacity: 0, device: device)
        glyphs = InstanceBuffer(capacity: 0, device: device)
        decorations = InstanceBuffer(capacity: 0, device: device)
    }

    /// Rebuilds the instances for `snapshot`, rasterizing glyphs into `atlas` as needed.
    ///
    /// The GPU must have finished every frame that used this slot.
    mutating func build(_ snapshot: ScreenSnapshot, atlas: GlyphAtlas, device: any MTLDevice) {
        let font = atlas.font
        let columns = snapshot.size.columns
        let cellCount = snapshot.size.rows * columns
        // Worst cases: every cell has a background, plus the cursor; every cell has a
        // glyph; every cell is underlined and struck through, plus the cursor.
        backgrounds.reserve(cellCount + 1, device: device)
        glyphs.reserve(cellCount, device: device)
        decorations.reserve(2 * cellCount + 1, device: device)

        let background = snapshot.background
        clearColor = MTLClearColor(
            red: Double(background.red) / 255,
            green: Double(background.green) / 255,
            blue: Double(background.blue) / 255,
            alpha: 1
        )
        let cellWidth = Float(font.cellWidth)
        let cellHeight = Float(font.cellHeight)
        let blockCursor = snapshot.cursor.flatMap { $0.shape == .block ? $0 : nil }

        for row in 0..<snapshot.size.rows {
            let y = Float(row) * cellHeight
            for column in 0..<columns {
                let cell = snapshot[row, column]
                let x = Float(column) * cellWidth
                let span: Float = cell.isWide ? 2 : 1
                if cell.background != background {
                    backgrounds.append(
                        RectInstance(
                            x: x, y: y, width: cellWidth, height: cellHeight,
                            color: PackedColor(cell.background)
                        )
                    )
                }
                if cell.character != " ",
                    let glyph = atlas.glyph(
                        for: cell.character, style: cell.style, isWide: cell.isWide
                    )
                {
                    let isUnderBlockCursor =
                        blockCursor?.row == row && blockCursor?.column == column
                    let color = isUnderBlockCursor ? cell.background : cell.foreground
                    glyphs.append(
                        GlyphInstance(
                            x: x + Float(glyph.left),
                            y: y + Float(glyph.top),
                            atlasX: glyph.atlasX,
                            atlasY: glyph.atlasY,
                            width: glyph.width,
                            height: glyph.height,
                            color: PackedColor(color),
                            atlas: glyph.kind.rawValue
                        )
                    )
                }
                if cell.style.contains(.underline) {
                    decorations.append(
                        line(x: x, y: y, top: font.underlineTop, span: span, cell: cell, font: font)
                    )
                }
                if cell.style.contains(.strikethrough) {
                    decorations.append(
                        line(
                            x: x, y: y, top: font.strikethroughTop, span: span, cell: cell,
                            font: font
                        )
                    )
                }
            }
        }
        if let cursor = snapshot.cursor {
            appendCursor(cursor, in: snapshot, font: font)
        }
    }

    /// A horizontal line across `span` cells from (`x`, `y`), `top` pixels below the
    /// cell's top, in the cell's foreground color.
    private func line(
        x: Float, y: Float, top: Int, span: Float, cell: Cell, font: TerminalFont
    ) -> RectInstance {
        RectInstance(
            x: x, y: y + Float(top),
            width: Float(font.cellWidth) * span, height: Float(font.lineThickness),
            color: PackedColor(cell.foreground)
        )
    }

    /// Adds the cursor: a block goes last among the backgrounds, so it covers every cell
    /// background (including a wide grapheme's second half) and the glyph is drawn over it;
    /// a bar or underline goes over the glyphs.
    private mutating func appendCursor(
        _ cursor: Cursor, in snapshot: ScreenSnapshot, font: TerminalFont
    ) {
        let cellWidth = Float(font.cellWidth)
        let cellHeight = Float(font.cellHeight)
        let x = Float(cursor.column) * cellWidth
        let y = Float(cursor.row) * cellHeight
        let width = snapshot[cursor.row, cursor.column].isWide ? 2 * cellWidth : cellWidth
        let thickness = Float(font.lineThickness)
        let color = PackedColor(cursor.color)
        switch cursor.shape {
        case .block:
            backgrounds.append(
                RectInstance(x: x, y: y, width: width, height: cellHeight, color: color)
            )
        case .bar:
            decorations.append(
                RectInstance(x: x, y: y, width: thickness, height: cellHeight, color: color)
            )
        case .underline:
            decorations.append(
                RectInstance(
                    x: x, y: y + cellHeight - thickness, width: width, height: thickness,
                    color: color
                )
            )
        }
    }
}
