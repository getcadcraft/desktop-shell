// SPDX-License-Identifier: Apache-2.0
// Finder icons and Quick Look thumbnails for DWG and DXF drawings: the picture the drawing carries (ORS.33, Mac half of ORS.19).
// NOT BUILT OR RUN YET: needs Xcode on the owner's Mac (macos/preview/build-preview.sh). Drawings with no picture: the system icon stays.
import QuickLook
import QuickLookThumbnailing
import CoreGraphics
import ImageIO
import Foundation

final class ThumbnailProvider: QLThumbnailProvider {
    override func provideThumbnail(for request: QLFileThumbnailRequest,
                                   _ handler: @escaping (QLThumbnailReply?, Error?) -> Void) {
        guard let png = DrawingPicture.png(of: request.fileURL, maxSide: Int(max(request.maximumSize.width, request.maximumSize.height) * request.scale)),
              let image = CGImageSourceCreateWithData(png as CFData, nil).flatMap({ CGImageSourceCreateImageAtIndex($0, 0, nil) }) else {
            handler(nil, DrawingPicture.NoPicture())
            return
        }
        let w = CGFloat(image.width), h = CGFloat(image.height)
        let k = min(request.maximumSize.width * request.scale / w, request.maximumSize.height * request.scale / h, 1) / request.scale
        let size = CGSize(width: w * k, height: h * k)
        handler(QLThumbnailReply(contextSize: size, drawing: { ctx in
            ctx.draw(image, in: CGRect(origin: .zero, size: size))
            return true
        }), nil)
    }
}
