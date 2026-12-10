import Metal
import Testing

@testable import TerminalRendering

struct GlyphAtlasTests {
    let device: any MTLDevice

    init() throws {
        device = try #require(MTLCreateSystemDefaultDevice())
    }

    private func makeAtlas(scale: Double = 1, maximumSize: Int = 8192) -> GlyphAtlas {
        GlyphAtlas(
            font: TerminalFont(RenderHarness.font, scale: scale), device: device,
            maximumSize: maximumSize
        )
    }

    @Test func aGlyphIsRasterizedOnceAndThenReused() throws {
        let atlas = makeAtlas()

        let first = try #require(atlas.glyph(for: "a", style: [], isWide: false))
        let second = try #require(atlas.glyph(for: "a", style: [.underline], isWide: false))
        let bold = try #require(atlas.glyph(for: "a", style: .bold, isWide: false))

        #expect((first.atlasX, first.atlasY) == (second.atlasX, second.atlasY))
        #expect((first.atlasX, first.atlasY) != (bold.atlasX, bold.atlasY))
    }

    @Test func aSpaceHasNothingToDraw() {
        #expect(makeAtlas().glyph(for: " ", style: [], isWide: false) == nil)
    }

    @Test func emojiAreColorGlyphsThatFitTheirCells() throws {
        let atlas = makeAtlas(scale: 2)
        let font = atlas.font

        let emoji = try #require(atlas.glyph(for: "😀", style: [], isWide: true))
        let letter = try #require(atlas.glyph(for: "M", style: [], isWide: false))

        #expect(emoji.kind == .color)
        #expect(letter.kind == .coverage)
        // The bitmap adds a pixel of padding and up to a pixel of rounding on each side.
        #expect(Int(emoji.width) <= 2 * font.cellWidth + 4)
        #expect(Int(emoji.height) <= font.cellHeight + 4)
    }

    @Test func growingKeepsEarlierGlyphsInPlace() throws {
        let atlas = makeAtlas()
        let first = try #require(atlas.glyph(for: "A", style: [], isWide: false))
        let initialWidth = atlas.coverageTexture.width

        // Enough distinct glyphs to overflow the initial texture.
        for scalar in 0x4E00..<0x4E00 + 1500 {
            _ = atlas.glyph(for: Character(Unicode.Scalar(scalar)!), style: [], isWide: true)
        }
        let again = try #require(atlas.glyph(for: "A", style: [], isWide: false))

        #expect(atlas.coverageTexture.width > initialWidth)
        #expect((again.atlasX, again.atlasY) == (first.atlasX, first.atlasY))
        #expect(!atlas.isFull)
    }

    @Test func aGlyphThatDoesNotFitMarksTheAtlasFull() {
        let atlas = makeAtlas(maximumSize: 64)

        let glyphs = (0x4E00..<0x4E00 + 100).map { scalar in
            atlas.glyph(for: Character(Unicode.Scalar(scalar)!), style: [], isWide: true)
        }

        #expect(glyphs.contains { $0 == nil })
        #expect(atlas.isFull)
    }

    @Test func aGlyphLargerThanAnyTextureIsSkippedWithoutFillingTheAtlas() {
        let atlas = makeAtlas(maximumSize: 4)

        #expect(atlas.glyph(for: "W", style: [], isWide: false) == nil)
        #expect(!atlas.isFull)
    }

    @Test func aDoubleScaleFontHasCellsTwiceAsLarge() {
        let single = TerminalFont(RenderHarness.font, scale: 1)
        let double = TerminalFont(RenderHarness.font, scale: 2)

        #expect(abs(double.cellWidth - 2 * single.cellWidth) <= 1)
        #expect(abs(double.cellHeight - 2 * single.cellHeight) <= 2)
        #expect(single.underlineTop + single.lineThickness <= single.cellHeight)
        #expect(single.strikethroughTop < single.baseline)
    }

    @Test(arguments: [1.5, 2])
    func aRescaledFontMatchesOneMadeAtThatScale(scale: Double) {
        let rescaled = TerminalFont(RenderHarness.font, scale: 1).scaled(to: scale)
        let direct = TerminalFont(RenderHarness.font, scale: scale)

        #expect(Self.geometry(of: rescaled) == Self.geometry(of: direct))
        // Identical bitmaps show each style draws in the same face at the same size.
        let styles: [CellStyle] = [[], .bold, .italic, [.bold, .italic]]
        for style in styles {
            let mine = rescaled.rasterize("g", style: style, isWide: false)
            let theirs = direct.rasterize("g", style: style, isWide: false)
            #expect(Self.placement(of: mine) == Self.placement(of: theirs))
            #expect(mine.pixels == theirs.pixels, "style \(style.rawValue)")
        }
    }

    private static func geometry(of font: TerminalFont) -> [Int] {
        [
            font.cellWidth, font.cellHeight, font.baseline, font.underlineTop,
            font.strikethroughTop, font.lineThickness,
        ]
    }

    private static func placement(of bitmap: GlyphBitmap) -> [Int] {
        [bitmap.width, bitmap.height, bitmap.left, bitmap.top]
    }
}

struct ShelfPackerTests {
    @Test func placesRectanglesLeftToRightThenOnANewShelf() {
        var packer = ShelfPacker(size: 10)

        let first = packer.insert(width: 6, height: 4)
        let second = packer.insert(width: 4, height: 4)
        let third = packer.insert(width: 4, height: 4)

        #expect(first.map { [$0.x, $0.y] } == [0, 0])
        #expect(second.map { [$0.x, $0.y] } == [6, 0])
        #expect(third.map { [$0.x, $0.y] } == [0, 4])
    }

    @Test func refusesWhatDoesNotFitUntilItGrows() {
        var packer = ShelfPacker(size: 8)
        _ = packer.insert(width: 8, height: 8)

        let refused = packer.insert(width: 8, height: 8)
        packer.grow(to: 16)
        let placed = packer.insert(width: 8, height: 8)

        #expect(refused == nil)
        #expect(placed.map { [$0.x, $0.y] } == [8, 0])
    }
}

struct FrameInstancesTests {
    /// The shaders read instances with these exact sizes (Shaders/Terminal.metal).
    @Test func instancesHaveTheLayoutTheShadersRead() {
        #expect(MemoryLayout<RectInstance>.stride == 20)
        #expect(MemoryLayout<GlyphInstance>.stride == 24)
        #expect(MemoryLayout<FrameUniforms>.stride == 16)
        // `setVertexBytes` copies this many bytes from one value, so they must all be its.
        #expect(MemoryLayout<FrameUniforms>.size == 16)
        #expect(MemoryLayout<GlyphInstance>.offset(of: \.atlasX) == 8)
        #expect(MemoryLayout<GlyphInstance>.offset(of: \.color) == 16)
    }

    @Test func colorsArePackedRedFirstAndOpaque() {
        let packed = PackedColor(RGBColor(red: 0x11, green: 0x22, blue: 0x33))
        #expect(packed.rawValue == 0xFF33_2211)
    }
}
