import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let file = URL(fileURLWithPath: CommandLine.arguments[1])
guard let source = CGImageSourceCreateWithURL(file as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
      let colorSpace = CGColorSpace(name: CGColorSpace.sRGB),
      let bitmap = CGContext(data: nil, width: image.width, height: image.height,
                             bitsPerComponent: 8, bytesPerRow: 0, space: colorSpace,
                             bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else {
    throw CocoaError(.fileReadCorruptFile)
}
let bounds = CGRect(x: 0, y: 0, width: image.width, height: image.height)
bitmap.setFillColor(red: 1, green: 244.0 / 255, blue: 228.0 / 255, alpha: 1)
bitmap.fill(bounds)
bitmap.draw(image, in: bounds)
let output = NSMutableData()
guard let result = bitmap.makeImage(),
      let destination = CGImageDestinationCreateWithData(output, UTType.png.identifier as CFString, 1, nil) else {
    throw CocoaError(.fileWriteUnknown)
}
CGImageDestinationAddImage(destination, result, nil)
guard CGImageDestinationFinalize(destination) else { throw CocoaError(.fileWriteUnknown) }
try output.write(to: file, options: .atomic)
