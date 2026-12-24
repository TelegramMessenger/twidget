import XCTest
import AppKit
import QuartzCore
import Twidget3D
import Twidget3DSandbox
@testable import WidgetSandbox
import WidgetSandboxProtocol

final class Twidget3DChannelTests: XCTestCase {
    override func setUpWithError() throws {
        try XCTSkipUnless(HTML3DSession.isAvailable, "Metal is not available")
    }

    /// The channel as a script's `__tw3d('bind', token)` would reach it: no engine on the Mac hands it out any more.
    private func bind(_ channel: Widget3DChannel, _ token: Int) -> Bool {
        if case .number(1) = channel.call([.string("bind"), .number(Double(token))]) { return true }
        return false
    }

    func testABoundSurfaceGivesTheRendererAMetalLayer() {
        let channel = Twidget3DBackend.channel(), renderer = SurfaceRenderer()
        defer { channel.destroy() }
        channel.connect(renderer)
        XCTAssertTrue(bind(channel, 1))
        XCTAssertEqual(channel.surfaceCount, 1)
        renderer.send(#"{"type":"ops","ops":[{"name":"data-tw3d","value":"1"}]}"#)
        XCTAssertTrue(renderer.layers["1"] is CAMetalLayer)
    }

    func testSurfacesPerWidgetAreCappedAndForgedTokensGetNoLayer() {
        let channel = Twidget3DBackend.channel(), renderer = SurfaceRenderer()
        defer { channel.destroy() }
        channel.connect(renderer)
        XCTAssertEqual((1 ... 40).filter { bind(channel, $0) }.count, channel.maxSurfaces)
        XCTAssertEqual(channel.surfaceCount, channel.maxSurfaces)
        XCTAssertNil(renderer.surfaceLayer?("999"))
        XCTAssertNil(renderer.surfaceLayer?("0"))
        XCTAssertNil(renderer.surfaceLayer?("-1"))
    }

    func testTeardownStopsTheSessionAndReleasesTheRenderer() {
        let channel = Twidget3DBackend.channel(), renderer = SurfaceRenderer()
        channel.connect(renderer)
        XCTAssertTrue(bind(channel, 1))
        let session = (channel.surface(1) as? Twidget3DSurface)?.session
        XCTAssertNotNil(session)
        channel.destroy()
        XCTAssertTrue(channel.isDestroyed)
        XCTAssertEqual(session?.stopReason, "destroyed")
        XCTAssertNil(renderer.surfaceLayer)
        XCTAssertNil(renderer.surfaceLayout)
    }

    func testMalformedGeometryIsRejectedThroughTheSeam() {
        let backend = Twidget3DBackend()
        let surface = backend.makeSurface()
        var diags: [String] = []
        surface.onDiag = { k, d in diags.append(k + "|" + d) }
        let positions = [Float](repeating: 0, count: 9)
        let index: [UInt16] = [0, 1, 60000]
        positions.withUnsafeBytes { p in
            index.withUnsafeBytes { i in
                _ = surface.call("geometry", [.string("geometry"), .number(1), .number(7), .bytes(Widget3DBytes(borrowedPointer: p.baseAddress!, length: p.count, kind: .float32)), .none, .none, .number(0), .bytes(Widget3DBytes(borrowedPointer: i.baseAddress!, length: i.count, kind: .uint16))])
            }
        }
        XCTAssertEqual(diags, ["3d-rejected|geometry 7"])
        XCTAssertEqual((surface as? Twidget3DSurface)?.session.stats.rejected, 1)
        surface.stop("test")
    }
}

final class SurfaceRenderer: Renderer, SurfaceHostingRenderer {
    let view = NSView(frame: CGRect(x: 0, y: 0, width: 300, height: 100))
    var onMessage: ((String) -> Void)?
    var onDiag: ((String, String) -> Void)?
    var surfaceLayer: ((String) -> CALayer?)?
    var surfaceLayout: ((String, CGSize, CGFloat, Bool) -> Void)?
    var layers: [String: CALayer] = [:]

    func load() { onMessage?("{\"type\":\"ready\"}") }

    func send(_ json: String) {
        guard let data = json.data(using: .utf8), let message = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any], let type = message["type"] as? String else { return }
        if type == "ops" {
            for case let op as [String: Any] in message["ops"] as? [Any] ?? [] {
                var tokens: [String] = []
                if op["name"] as? String == "data-tw3d", let v = op["value"] as? String { tokens.append(v) }
                for case let pair as [Any] in op["attrs"] as? [Any] ?? [] where pair.first as? String == "data-tw3d" {
                    if let v = pair.last as? String { tokens.append(v) }
                }
                for token in tokens where layers[token] == nil {
                    if let layer = surfaceLayer?(token) {
                        layers[token] = layer
                        surfaceLayout?(token, CGSize(width: 100, height: 50), 2, true)
                    }
                }
            }
            onMessage?("{\"type\":\"size\",\"width\":300,\"height\":100}")
        } else if type == "query", let qid = message["qid"] as? Int {
            DispatchQueue.main.async { [weak self] in self?.onMessage?("{\"type\":\"result\",\"qid\":\(qid),\"result\":null}") }
        }
    }

    func setTheme(_ theme: String) {}
    func evaluate(_ script: String, completion: @escaping (String?) -> Void) { completion(nil) }
    func destroy() {}
}

final class Twidget3DLibraryTests: XCTestCase {
    func testProvideThreeDeclinesUnderProfileOne() {
        XCTAssertFalse(Twidget3DLibrary.provideThree(to: SandboxResources()))
    }
}
