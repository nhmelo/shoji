import CoreGraphics
import CoreText
import Metal

/// The font a surface draws with at one backing scale: its bold and italic variants, the
/// cell geometry it implies, and rasterizing graphemes into bitmaps.
///
/// Everything is in device pixels, so a change of backing scale means a new
/// `TerminalFont` from ``scaled(to:)``, and new bitmaps for every glyph.
struct TerminalFont {
    /// The width of a cell.
    let cellWidth: Int
    /// The height of a cell.
    let cellHeight: Int
    /// The distance from a cell's top to the text baseline.
    let baseline: Int
    /// The distance from a cell's top to the top of an underline.
    let underlineTop: Int
    /// The distance from a cell's top to the top of a strikethrough.
    let strikethroughTop: Int
    /// The thickness of underlines, strikethroughs and the bar and underline cursors.
    let lineThickness: Int

    /// Indexed by ``variantIndex(_:)``: regular, bold, italic, bold italic.
    private let variants: [CTFont]
    /// The font's size in points; `variants` are this size times the backing scale.
    private let pointSize: Double

    /// Creates the terminal font for `font`, at its point size, on a display with `scale`
    /// pixels per point.
    ///
    /// Finding the bold and italic faces waits on the system font service (`fontd`), which
    /// has been seen never to answer, so do it once per font and use ``scaled(to:)`` for
    /// other scales.
    init(_ font: CTFont, scale: Double) {
        let variants = [
            font,
            Self.variant(of: font, traits: .traitBold),
            Self.variant(of: font, traits: .traitItalic),
            Self.variant(of: font, traits: [.traitBold, .traitItalic]),
        ]
        self.init(variants: variants, pointSize: CTFontGetSize(font), scale: scale)
    }

    /// This font on a display with `scale` pixels per point: the same faces at a new size,
    /// with no font lookup.
    func scaled(to scale: Double) -> TerminalFont {
        TerminalFont(variants: variants, pointSize: pointSize, scale: scale)
    }

    /// Creates the terminal font from `variants`, indexed like ``variants``, drawn at
    /// `pointSize` on a display with `scale` pixels per point.
    private init(variants: [CTFont], pointSize: Double, scale: Double) {
        self.pointSize = pointSize
        self.variants = variants.map {
            CTFontCreateCopyWithAttributes($0, pointSize * scale, nil, nil)
        }
        let regular = self.variants[0]

        let ascent = Int(CTFontGetAscent(regular).rounded(.up))
        let descent = Int(CTFontGetDescent(regular).rounded(.up))
        let leading = max(0, Int(CTFontGetLeading(regular).rounded()))
        cellWidth = max(1, Int(Self.advance(of: "M", in: regular).rounded(.up)))
        cellHeight = max(1, ascent + descent + leading)
        baseline = ascent + leading / 2
        lineThickness = max(1, Int(CTFontGetUnderlineThickness(regular).rounded()))
        // Core Text gives the underline's centre, below the baseline as a negative number.
        let underlineCentre = baseline - Int(CTFontGetUnderlinePosition(regular).rounded())
        underlineTop = min(underlineCentre - lineThickness / 2, cellHeight - lineThickness)
        strikethroughTop =
            baseline - Int((CTFontGetXHeight(regular) / 2).rounded()) - lineThickness / 2
    }

    /// Draws `character` in the variant `style` selects, as a bitmap placed relative to
    /// the top left of a cell.
    ///
    /// Color glyphs (emoji) are centred in the cells they span, one or two when `isWide`,
    /// and scaled down when needed to fit them. Other glyphs keep their natural size and
    /// position, and may overhang their cell.
    ///
    /// - Complexity: Allocates. Call once per glyph, never per frame.
    func rasterize(_ character: Character, style: CellStyle, isWide: Bool) -> GlyphBitmap {
        let font = variants[Self.variantIndex(style)]
        let string = String(character)
        let line = Self.line(string, font: font)
        let length = CFIndex(string.utf16.count)
        let drawingFont = CTFontCreateForString(
            font, string as CFString, CFRange(location: 0, length: length))
        let isColor = CTFontGetSymbolicTraits(drawingFont).contains(.traitColorGlyphs)

        let bounds = CTLineGetBoundsWithOptions(line, .useGlyphPathBounds)
        guard isColor else {
            return draw(line, bounds: bounds, scale: 1, inset: 0, kind: .coverage)
        }
        // Centre the emoji's ink in its cells, shrunk if needed to fit them.
        let spanWidth = Double(cellWidth * (isWide ? 2 : 1))
        let fit = min(1, spanWidth / bounds.width, Double(cellHeight) / bounds.height)
        let inset = ((spanWidth - bounds.width * fit) / 2 - bounds.minX * fit).rounded()
        return draw(line, bounds: bounds, scale: fit, inset: inset, kind: .color)
    }

    /// The index into ``variants`` for the bold and italic bits of `style`.
    private static func variantIndex(_ style: CellStyle) -> Int {
        (style.contains(.bold) ? 1 : 0) + (style.contains(.italic) ? 2 : 0)
    }

    /// Draws `line`, whose ink lies in `bounds` (baseline at y = 0, y up), magnified by
    /// `scale` and moved `inset` pixels right.
    private func draw(
        _ line: CTLine, bounds: CGRect, scale: Double, inset: Double, kind: GlyphAtlasKind
    ) -> GlyphBitmap {
        guard !bounds.isEmpty, bounds.width.isFinite, bounds.height.isFinite else {
            return GlyphBitmap(kind: kind, width: 0, height: 0, left: 0, top: 0, pixels: [])
        }
        // One pixel of padding keeps antialiasing at the ink's edge inside the bitmap.
        let left = Int((bounds.minX * scale).rounded(.down)) - 1
        let right = Int((bounds.maxX * scale).rounded(.up)) + 1
        let bottom = Int((bounds.minY * scale).rounded(.down)) - 1
        let top = Int((bounds.maxY * scale).rounded(.up)) + 1
        let width = right - left
        let height = top - bottom
        let bytesPerPixel = kind.bytesPerPixel
        var pixels = [UInt8](repeating: 0, count: width * height * bytesPerPixel)

        pixels.withUnsafeMutableBytes { buffer in
            // Safe: the context draws only into `buffer`, which is exactly
            // `height` rows of `width * bytesPerPixel` bytes, and it doesn't outlive
            // this closure.
            guard
                let context = CGContext(
                    data: buffer.baseAddress,
                    width: width,
                    height: height,
                    bitsPerComponent: 8,
                    bytesPerRow: width * bytesPerPixel,
                    space: kind.colorSpace,
                    bitmapInfo: kind.bitmapInfo
                )
            else {
                preconditionFailure("couldn't create a \(width)×\(height) glyph bitmap context")
            }
            context.setAllowsFontSmoothing(false)
            context.setShouldAntialias(true)
            // Coverage bitmaps draw white on black, so each byte is the coverage.
            context.setFillColor(gray: 1, alpha: 1)
            context.translateBy(x: Double(-left), y: Double(-bottom))
            context.scaleBy(x: scale, y: scale)
            context.textPosition = .zero
            CTLineDraw(line, context)
        }
        return GlyphBitmap(
            kind: kind,
            width: width,
            height: height,
            left: left + Int(inset),
            top: baseline - top,
            pixels: pixels
        )
    }

    /// A one-line layout of `string` in `font`, falling back to other fonts (emoji, CJK)
    /// for characters `font` lacks, and drawing in the context's fill color.
    private static func line(_ string: String, font: CTFont) -> CTLine {
        let attributes =
            [
                kCTFontAttributeName: font,
                kCTForegroundColorFromContextAttributeName: true,
            ] as CFDictionary
        let attributed = CFAttributedStringCreate(nil, string as CFString, attributes)
        guard let attributed else {
            preconditionFailure("couldn't create an attributed string for a glyph")
        }
        return CTLineCreateWithAttributedString(attributed)
    }

    /// `font` with `traits`, or `font` itself when it has no such variant.
    private static func variant(of font: CTFont, traits: CTFontSymbolicTraits) -> CTFont {
        CTFontCreateCopyWithSymbolicTraits(font, 0, nil, traits, traits) ?? font
    }

    /// The advance of `character` in `font`, in the font's units (pixels here).
    private static func advance(of character: Character, in font: CTFont) -> Double {
        CTLineGetTypographicBounds(line(String(character), font: font), nil, nil, nil)
    }
}

/// A rasterized glyph, positioned relative to the top left of its cell.
struct GlyphBitmap {
    /// Which atlas the glyph belongs in, and so the pixel format of ``pixels``.
    let kind: GlyphAtlasKind
    /// The width in pixels; 0 when the glyph has no ink (a space).
    let width: Int
    /// The height in pixels.
    let height: Int
    /// The distance from the cell's left edge to the bitmap's, rightward.
    let left: Int
    /// The distance from the cell's top edge to the bitmap's, downward.
    let top: Int
    /// Rows from the top, `width * kind.bytesPerPixel` bytes each.
    let pixels: [UInt8]
}

extension GlyphAtlasKind {
    /// The size of one pixel in this atlas.
    var bytesPerPixel: Int {
        switch self {
        case .coverage: 1
        case .color: 4
        }
    }

    /// The texture format of this atlas.
    var pixelFormat: MTLPixelFormat {
        switch self {
        case .coverage: .r8Unorm
        case .color: .bgra8Unorm
        }
    }

    fileprivate var colorSpace: CGColorSpace {
        switch self {
        case .coverage: CGColorSpaceCreateDeviceGray()
        case .color: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
        }
    }

    /// Matches ``pixelFormat``: one gray byte, or premultiplied BGRA.
    fileprivate var bitmapInfo: UInt32 {
        switch self {
        case .coverage:
            CGImageAlphaInfo.none.rawValue
        case .color:
            CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        }
    }
}
