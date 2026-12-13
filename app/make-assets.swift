// make-assets.swift — generates AppIcon master PNG + DMG background PNG
// Run: swift make-assets.swift   (build.sh does this automatically when assets are missing)
import AppKit

func savePNG(_ image: NSImage, to path: String, pixelsWide: Int, pixelsHigh: Int) {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: pixelsWide, pixelsHigh: pixelsHigh,
                               bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                               colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: pixelsWide, height: pixelsHigh)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    image.draw(in: NSRect(x: 0, y: 0, width: pixelsWide, height: pixelsHigh))
    NSGraphicsContext.restoreGraphicsState()
    // Edge/shadow pixels are stored premultiplied; un-premultiplying at tiny alpha turns rounding
    // noise into coloured fringe. The artwork is neutral grey, so force partial-alpha pixels to grey.
    if let p = rep.bitmapData {
        for y in 0..<pixelsHigh {
            for x in 0..<pixelsWide {
                let o = y * rep.bytesPerRow + x * 4
                if p[o+3] < 255 {
                    let g = UInt8((Int(p[o]) + Int(p[o+1]) + Int(p[o+2]) + 1) / 3)
                    p[o] = g; p[o+1] = g; p[o+2] = g
                }
            }
        }
    }
    try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
}

// ---------------------------------------------------------------- helpers
let RIM_WIDTH: CGFloat = 12
let RIM_TOP: CGFloat = 0.24
let RIM_BOTTOM: CGFloat = 0.14

extension NSBezierPath {
    var cgPath: CGPath {
        let p = CGMutablePath(); var pts = [NSPoint](repeating: .zero, count: 3)
        for i in 0..<elementCount {
            switch element(at: i, associatedPoints: &pts) {
            case .moveTo: p.move(to: pts[0])
            case .lineTo: p.addLine(to: pts[0])
            case .curveTo, .cubicCurveTo: p.addCurve(to: pts[2], control1: pts[0], control2: pts[1])
            case .quadraticCurveTo: p.addQuadCurve(to: pts[1], control: pts[0])
            case .closePath: p.closeSubpath()
            @unknown default: break
            }
        }
        return p
    }
}

/// Vertical multi-stop gradient (top = t 0) rendered per pixel with triangular dither. Opaque RGB.
func ditheredGradient(size n: Int, stops: [(Double, (Int, Int, Int))]) -> CGImage? {
    var buf = [UInt8](repeating: 255, count: n * n * 4)
    var rng = SystemRandomNumberGenerator()
    func color(_ t: Double, _ c: Int) -> Double {
        for i in 1..<stops.count where t <= stops[i].0 || i == stops.count - 1 {
            let (t0, a) = stops[i-1], (t1, b) = stops[i]
            let k = max(0, min(1, (t - t0) / (t1 - t0)))
            let ca = [a.0, a.1, a.2][c], cb = [b.0, b.1, b.2][c]
            return Double(ca) + (Double(cb) - Double(ca)) * k
        }
        return 0
    }
    for row in 0..<n {                       // row 0 = top of the image
        let t = Double(row) / Double(n - 1)
        let v = (0..<3).map { color(t, $0) }
        for x in 0..<n {
            for c in 0..<3 {
                let d = Double.random(in: 0..<1, using: &rng) - Double.random(in: 0..<1, using: &rng)
                buf[(row * n + x) * 4 + c] = UInt8(max(0, min(255, (v[c] + d).rounded())))
            }
        }
    }
    let prov = CGDataProvider(data: Data(buf) as CFData)!
    return CGImage(width: n, height: n, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: n * 4,
                   space: CGColorSpaceCreateDeviceRGB(),
                   bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                   provider: prov, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
}

// ---------------------------------------------------------------- app icon (1024 master)
func makeIcon() -> NSImage {
    let S: CGFloat = 1024
    let img = NSImage(size: NSSize(width: S, height: S))
    img.lockFocus()

    // Apple-style margin: artwork squircle ~824pt centered
    let inset: CGFloat = 100
    let rect = NSRect(x: inset, y: inset, width: S - 2*inset, height: S - 2*inset)
    let squircle = NSBezierPath(roundedRect: rect, xRadius: 185, yRadius: 185)

    // graphite: grey top → black bottom, drawn per pixel with ±1 LSB triangular dither (no banding)
    NSGraphicsContext.saveGraphicsState()
    squircle.addClip()
    if let bg = ditheredGradient(size: Int(S),
                                 stops: [(0.00, (0x5A, 0x5A, 0x60)), (0.55, (0x24, 0x24, 0x27)), (1.00, (0x07, 0x07, 0x08))]) {
        NSGraphicsContext.current!.cgContext.draw(bg, in: CGRect(x: 0, y: 0, width: S, height: S))
    }
    NSGraphicsContext.restoreGraphicsState()

    // thin inner rim: white ~10%, brighter at the top
    NSGraphicsContext.saveGraphicsState()
    let cg = NSGraphicsContext.current!.cgContext
    let hi = NSBezierPath(roundedRect: rect.insetBy(dx: 6, dy: 6), xRadius: 180, yRadius: 180)
    cg.addPath(hi.cgPath)
    cg.setLineWidth(RIM_WIDTH)
    cg.replacePathWithStrokedPath()
    cg.clip()
    let rimGrad = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(),
                             colors: [NSColor.white.withAlphaComponent(RIM_TOP).cgColor,
                                      NSColor.white.withAlphaComponent(RIM_BOTTOM).cgColor] as CFArray,
                             locations: [0, 1])!
    cg.drawLinearGradient(rimGrad, start: CGPoint(x: 0, y: rect.maxY), end: CGPoint(x: 0, y: rect.minY), options: [])
    NSGraphicsContext.restoreGraphicsState()

    // glyph: stacked layers (same motif as the menu-bar icon)
    let cfg = NSImage.SymbolConfiguration(pointSize: 430, weight: .medium)
    if let sym = NSImage(systemSymbolName: "square.3.layers.3d", accessibilityDescription: nil)?
        .withSymbolConfiguration(cfg) {
        let tinted = NSImage(size: sym.size)
        tinted.lockFocus()
        sym.draw(at: .zero, from: .zero, operation: .sourceOver, fraction: 1)
        NSColor.white.set()
        NSRect(origin: .zero, size: sym.size).fill(using: .sourceAtop)
        tinted.unlockFocus()
        let g = tinted.size
        // shadow
        let shadow = NSShadow()
        shadow.shadowColor = NSColor.black.withAlphaComponent(0.55)
        shadow.shadowBlurRadius = 24
        shadow.shadowOffset = NSSize(width: 0, height: -12)
        shadow.set()
        tinted.draw(in: NSRect(x: (S-g.width*1.0)/2, y: (S-g.height*1.0)/2 + 8,
                               width: g.width, height: g.height))
    }
    img.unlockFocus()
    return img
}

// ---------------------------------------------------------------- dmg background (560x340 pt @2x)
func makeDMGBackground() -> NSImage {
    let W: CGFloat = 1120, H: CGFloat = 680   // @2x of 560x340
    let img = NSImage(size: NSSize(width: W, height: H))
    img.lockFocus()

    NSGradient(colors: [
        NSColor(calibratedWhite: 0.075, alpha: 1),   // near-black graphite
        NSColor(calibratedWhite: 0.02, alpha: 1)
    ])!.draw(in: NSRect(x: 0, y: 0, width: W, height: H), angle: -90)

    // faint grey glow top-right
    NSColor(calibratedWhite: 0.6, alpha: 0.045).setFill()
    NSBezierPath(ovalIn: NSRect(x: W-420, y: H-420, width: 560, height: 560)).fill()

    func text(_ s: String, size: CGFloat, weight: NSFont.Weight, color: NSColor, at p: NSPoint, centered: Bool = false) {
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: size, weight: weight),
            .foregroundColor: color
        ]
        let str = NSAttributedString(string: s, attributes: attrs)
        var pt = p
        if centered { pt.x -= str.size().width / 2 }
        str.draw(at: pt)
    }

    // title + subtitle (coordinates in @2x pixels; Finder origin bottom-left)
    text("MultiP-lace", size: 64, weight: .bold, color: .white, at: NSPoint(x: W/2, y: H-140), centered: true)
    text("one app · many profiles", size: 30, weight: .regular,
         color: NSColor(calibratedWhite: 0.68, alpha: 0.85),
         at: NSPoint(x: W/2, y: H-196), centered: true)

    // arrow between icon slots (app at x=140pt, Applications at x=420pt → @2x: 280 / 840; icons sit ~y=150pt → @2x 300)
    let y: CGFloat = 330
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 470, y: y))
    arrow.line(to: NSPoint(x: 620, y: y))
    arrow.move(to: NSPoint(x: 580, y: y+40))
    arrow.line(to: NSPoint(x: 620, y: y))
    arrow.line(to: NSPoint(x: 580, y: y-40))
    arrow.lineWidth = 14
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    NSColor(calibratedWhite: 0.82, alpha: 0.9).setStroke()
    arrow.stroke()

    // No baked labels — clean minimal look (icons + arrow only). The Applications symlink is
    // blanked in build.sh (space name); the app's un-removable Finder label stays dark-on-black
    // (near-invisible) with the minimum text size.

    img.unlockFocus()
    return img
}

// ---------------------------------------------------------------- write
let dir = FileManager.default.currentDirectoryPath
savePNG(makeIcon(), to: dir + "/assets/icon_1024.png", pixelsWide: 1024, pixelsHigh: 1024)
savePNG(makeDMGBackground(), to: dir + "/assets/dmg-bg.png", pixelsWide: 1120, pixelsHigh: 680)
print("assets written: assets/icon_1024.png, assets/dmg-bg.png")
