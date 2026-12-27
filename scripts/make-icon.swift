// 生成应用图标：swift scripts/make-icon.swift src-tauri/icons
import AppKit

let output = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)

func draw(_ pixels: Int) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let context = NSGraphicsContext.current!.cgContext
    context.scaleBy(x: CGFloat(pixels) / 1024, y: CGFloat(pixels) / 1024)

    // 底板：macOS 图标的标准尺寸和圆角。
    let tile = NSBezierPath(
        roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185)
    NSGradient(
        starting: NSColor(srgbRed: 0.27, green: 0.62, blue: 1.0, alpha: 1),
        ending: NSColor(srgbRed: 0.05, green: 0.31, blue: 0.84, alpha: 1))!.draw(in: tile, angle: -90)

    // 显示器，里面一个向上的箭头表示上传。
    NSColor.white.setStroke()
    let lines = NSBezierPath()
    lines.lineWidth = 46
    lines.lineCapStyle = .round
    lines.lineJoinStyle = .round
    lines.appendRoundedRect(
        NSRect(x: 262, y: 408, width: 500, height: 330), xRadius: 44, yRadius: 44)
    lines.move(to: NSPoint(x: 512, y: 408))
    lines.line(to: NSPoint(x: 512, y: 304))
    lines.move(to: NSPoint(x: 398, y: 304))
    lines.line(to: NSPoint(x: 626, y: 304))
    lines.move(to: NSPoint(x: 512, y: 496))
    lines.line(to: NSPoint(x: 512, y: 648))
    lines.move(to: NSPoint(x: 442, y: 580))
    lines.line(to: NSPoint(x: 512, y: 650))
    lines.line(to: NSPoint(x: 582, y: 580))
    lines.stroke()
    return rep.representation(using: .png, properties: [:])!
}

let set = output.appendingPathComponent("icon.iconset", isDirectory: true)
try! FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    try! draw(size).write(to: set.appendingPathComponent("icon_\(size)x\(size).png"))
    try! draw(size * 2).write(to: set.appendingPathComponent("icon_\(size)x\(size)@2x.png"))
}
let tool = Process()
tool.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
tool.arguments = ["-c", "icns", set.path, "-o", output.appendingPathComponent("icon.icns").path]
try! tool.run()
tool.waitUntilExit()
try! FileManager.default.removeItem(at: set)
try! draw(32).write(to: output.appendingPathComponent("32x32.png"))
try! draw(128).write(to: output.appendingPathComponent("128x128.png"))
try! draw(256).write(to: output.appendingPathComponent("128x128@2x.png"))
