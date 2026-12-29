#!/usr/bin/env swift
// Rebuild the checked-in icons after replacing apps/shared/app-icon-master.png.
// Run from the repository root on macOS. Normal builds use the exports directly.
import AppKit

let files = FileManager.default
let source = URL(fileURLWithPath: "apps/shared/app-icon-master.png")
guard let input = CGImageSourceCreateWithURL(source as CFURL, nil),
      let artwork = CGImageSourceCreateImageAtIndex(input, 0, nil),
      artwork.width == artwork.height, artwork.width >= 1024 else {
    fatalError("Expected a square PNG of at least 1024 pixels at \(source.path)")
}

func png(_ size: Int, inset: Int = 0) -> Data {
    let context = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8,
                            bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    context.interpolationQuality = .high
    let side = size - 2 * inset
    context.draw(artwork, in: CGRect(x: inset, y: inset, width: side, height: side))
    let image = NSBitmapImageRep(cgImage: context.makeImage()!)
    return image.representation(using: .png, properties: [:])!
}

let temporary = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
let iconset = temporary.appendingPathComponent("AppIcon.iconset")
try files.createDirectory(at: iconset, withIntermediateDirectories: true)
defer { try? files.removeItem(at: temporary) }

// The Dock needs a little more transparent space around the cover.
for points in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let size = points * scale
        let suffix = scale == 2 ? "@2x" : ""
        let name = "icon_\(points)x\(points)\(suffix).png"
        let inset = Int((Double(size) * 56 / 1024).rounded())
        try png(size, inset: inset).write(to: iconset.appendingPathComponent(name))
    }
}

let icns = temporary.appendingPathComponent("AppIcon.icns")
let tool = try Process.run(URL(fileURLWithPath: "/usr/bin/iconutil"),
                           arguments: ["-c", "icns", iconset.path, "-o", icns.path])
tool.waitUntilExit()
guard tool.terminationStatus == 0 else { exit(1) }

let mac = URL(fileURLWithPath: "apps/macos/assets/AppIcon.icns")
try files.createDirectory(at: mac.deletingLastPathComponent(), withIntermediateDirectories: true)
try Data(contentsOf: icns).write(to: mac, options: .atomic)
try png(128).write(to: URL(fileURLWithPath: "crates/note-ui/assets/app-icon.png"), options: .atomic)
