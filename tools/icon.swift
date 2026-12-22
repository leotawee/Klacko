import Cocoa

// Renders the ThocKey app icon: black square, white 1-unit key strokes on a
// 16x16 unit grid. argv[1] = output iconset directory.
// Top row: three 4x4 keys at x=1,6,11 y=9 (middle one pressed = solid white).
// Bottom: 14x4 space-bar outline at x=1 y=3, with a 2x2 solid cursor inside.

let grid = 16
let outDir = CommandLine.arguments[1]
try? FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)

func render(px: Int, name: String) {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px,
                               bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                               isPlanar: false, colorSpaceName: .deviceRGB,
                               bytesPerRow: 0, bitsPerPixel: 0)!
    let ctx = NSGraphicsContext(bitmapImageRep: rep)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = ctx

    let s = CGFloat(px) / CGFloat(grid)
    NSColor.black.setFill()
    NSBezierPath(rect: NSRect(x: 0, y: 0, width: CGFloat(px), height: CGFloat(px))).fill()
    NSColor.white.setFill()

    func fillUnit(_ x: Int, _ y: Int, _ w: Int, _ h: Int) {
        NSBezierPath(rect: NSRect(x: CGFloat(x) * s, y: CGFloat(y) * s,
                                  width: CGFloat(w) * s, height: CGFloat(h) * s)).fill()
    }
    // 1-unit outline: white square with a black (grid-1 unit) core.
    func outlineUnit(_ x: Int, _ y: Int, _ w: Int, _ h: Int) {
        fillUnit(x, y, w, h)
        NSColor.black.setFill()
        fillUnit(x + 1, y + 1, w - 2, h - 2)
        NSColor.white.setFill()
    }

    outlineUnit(1, 9, 4, 4)
    fillUnit(6, 9, 4, 4)      // pressed key
    outlineUnit(11, 9, 4, 4)
    outlineUnit(1, 3, 14, 4)  // space bar
    fillUnit(12, 4, 2, 2)     // typing cursor

    ctx.flushGraphics()
    NSGraphicsContext.restoreGraphicsState()
    let png = rep.representation(using: .png, properties: [:])!
    try! png.write(to: URL(fileURLWithPath: outDir).appendingPathComponent(name))
}

// Exactly the 10 canonical iconset entries; 64 and 1024 px appear only as @2x.
for (name, px) in [("icon_16x16.png", 16), ("icon_16x16@2x.png", 32),
                   ("icon_32x32.png", 32), ("icon_32x32@2x.png", 64),
                   ("icon_128x128.png", 128), ("icon_128x128@2x.png", 256),
                   ("icon_256x256.png", 256), ("icon_256x256@2x.png", 512),
                   ("icon_512x512.png", 512), ("icon_512x512@2x.png", 1024)] {
    render(px: px, name: name)
}
