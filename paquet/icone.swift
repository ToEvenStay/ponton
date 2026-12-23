// Dessine l'icône de Ponton : creer-app.sh l'appelle avec le dossier .iconset à remplir.
import AppKit

let out = CommandLine.arguments[1]
try FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true)

func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = CGFloat(px) / 1024
    func box(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) -> NSBezierPath {
        NSBezierPath(roundedRect: NSRect(x: x * s, y: y * s, width: w * s, height: h * s), xRadius: r * s, yRadius: r * s)
    }
    func color(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1) -> NSColor {
        NSColor(srgbRed: r, green: g, blue: b, alpha: a)
    }
    let tile = box(100, 100, 824, 824, 185)
    NSGradient(starting: color(0.02, 0.30, 0.36), ending: color(0.16, 0.62, 0.64))!.draw(in: tile, angle: 90)
    tile.addClip()
    // Reflets sur l'eau.
    color(1, 1, 1, 0.16).setFill()
    box(190, 300, 250, 26, 13).fill()
    box(560, 246, 300, 26, 13).fill()
    box(300, 192, 190, 26, 13).fill()
    // Le Dock, qui sort du cadre à droite.
    color(1, 1, 1, 0.38).setFill()
    box(566, 400, 500, 250, 74).fill()
    color(1, 1, 1, 0.75).setFill()
    box(612, 446, 158, 158, 42).fill()
    box(806, 446, 158, 158, 42).fill()
    // Le ponton, amarré contre lui, avec sa pochette et ses deux lignes.
    color(1, 0.96, 0.88).setFill()
    box(168, 400, 362, 250, 74).fill()
    color(0.95, 0.42, 0.25).setFill()
    box(212, 446, 158, 158, 42).fill()
    color(0.03, 0.28, 0.33).setFill()
    box(398, 540, 92, 30, 15).fill()
    color(0.03, 0.28, 0.33, 0.45).setFill()
    box(398, 480, 62, 30, 15).fill()
    return rep.representation(using: .png, properties: [:])!
}

for size in [16, 32, 128, 256, 512] {
    try draw(size).write(to: URL(fileURLWithPath: "\(out)/icon_\(size)x\(size).png"))
    try draw(size * 2).write(to: URL(fileURLWithPath: "\(out)/icon_\(size)x\(size)@2x.png"))
}
