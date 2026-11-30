import Foundation
import XCTest
@testable import Flick

final class RemoteClientTests: XCTestCase {
    func testDecodesCapturedHelloAndLibrary() async throws {
        let helloFixture = try fixture("hello")
        let libraryFixture = try fixture("library")
        let client = try client { request in
            if request.url?.path == "/v1/hello" { return (200, helloFixture) }
            XCTAssertEqual(request.url?.path, "/v1/library")
            XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer fixture-token")
            return (200, libraryFixture)
        }

        let hello = try await client.hello()
        XCTAssertEqual(hello.version, 1)
        XCTAssertEqual(hello.serverName, "Flick iOS Verification")
        XCTAssertTrue(hello.pairingOpen)

        let library = try await client.library()
        XCTAssertEqual(library.playbackQualities, [.original, .high1080, .standard1080, .low720, .data480])
        XCTAssertEqual(library.videos.count, 2)
        let episode = try XCTUnwrap(library.videos.first { $0.episode != nil })
        XCTAssertEqual(episode.episode?.show, "Flick Test")
        XCTAssertEqual(episode.episode?.season, 1)
        XCTAssertEqual(episode.episode?.number, 2)
        XCTAssertEqual(episode.duration, 24)
        XCTAssertTrue(episode.complete)
        XCTAssertEqual(episode.subtitles.first?.fileName, "Flick Test S01E02.en.srt")
    }

    func testPairingUsesASCIIAndKeepsTheAddressEnteredByTheUser() async throws {
        let success = try fixture("pair-success")
        let client = try client { request in
            XCTAssertEqual(request.url?.host, "flick.example")
            XCTAssertEqual(request.url?.path, "/v1/pair")
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertNil(request.value(forHTTPHeaderField: "Authorization"))
            return (200, success)
        }
        var unpaired = client
        unpaired.token = nil
        let token = try await unpaired.pair(code: "012345")
        XCTAssertEqual(token, String(repeating: "a", count: 64))
        XCTAssertEqual(unpaired.address.label, "flick.example:47117")
        do {
            _ = try await unpaired.pair(code: "٠١٢٣٤٥")
            XCTFail("Expected invalid code")
        } catch RemoteError.invalidCode {}
    }

    func testPairingAndAuthorizationErrorsFromCapturedResponses() async throws {
        let wrong = try fixture("pair-wrong")
        let wrongClient = try client { _ in (403, wrong) }
        do {
            _ = try await wrongClient.pair(code: "012345")
            XCTFail("Expected wrong-code response")
        } catch RemoteError.server(403, let message) {
            XCTAssertTrue(message?.contains("4 attempts left") == true)
        }

        let closed = try fixture("pair-closed")
        let closedClient = try client { _ in (404, closed) }
        do {
            _ = try await closedClient.pair(code: "012345")
            XCTFail("Expected closed pairing response")
        } catch RemoteError.noCode {}

        let unpaired = try fixture("library-unpaired")
        let unauthorizedClient = try client { _ in (401, unpaired) }
        do {
            _ = try await unauthorizedClient.library()
            XCTFail("Expected expired token")
        } catch RemoteError.unpaired {}
    }

    func testURLsAndInvalidAddresses() throws {
        let address = try ServerAddress(" HTTP://Flick.Example ")
        let client = RemoteClient(address: address)
        XCTAssertEqual(address.label, "flick.example:47117")
        XCTAssertEqual(client.mediaURL(id: "abc/def ?#", quality: .original).absoluteString,
                       "http://flick.example:47117/v1/media/abc%2Fdef%20%3F%23")
        XCTAssertEqual(client.mediaURL(id: "xyz", quality: .low720).absoluteString,
                       "http://flick.example:47117/v1/hls/xyz/720p/index.m3u8")
        XCTAssertEqual(client.mediaURL(id: "xyz", quality: .data480, file: "0.m4s").absoluteString,
                       "http://flick.example:47117/v1/hls/xyz/480p/0.m4s")
        XCTAssertEqual(try ServerAddress("[fd7a:115c:a1e0::1]:8000").label, "[fd7a:115c:a1e0::1]:8000")
        for value in ["", "x:0", "x:65536", "host:", "https://host", "a@host:123", "host/x", "host#secret", "host?foo"] {
            XCTAssertThrowsError(try ServerAddress(value), value)
        }
    }

    func testPlainSubtitleFormats() throws {
        let vtt = "WEBVTT\r\n\r\n00:01.500 --> 00:03.000 align:start\r\n<i>One</i>\r\nTwo\r\n"
        let cues = try SubtitleCues(data: Data(vtt.utf8), extension: "vtt")
        XCTAssertNil(cues.text(at: 1))
        XCTAssertEqual(cues.text(at: 1.5), "One\nTwo")
        XCTAssertNil(cues.text(at: 3))

        let ass = "[Events]\nFormat: Layer, Start, End, Text\nDialogue: 0,0:00:01.50,0:00:03.00,{\\i1}One, two\\NThree"
        let styled = try SubtitleCues(data: Data(ass.utf8), extension: "ass")
        XCTAssertEqual(styled.text(at: 2), "One, two\nThree")
    }

    private func client(handler: @escaping StubURLProtocol.Handler) throws -> RemoteClient {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StubURLProtocol.self]
        StubURLProtocol.handler = handler
        let address = try ServerAddress("flick.example")
        return RemoteClient(address: address, token: "fixture-token", session: URLSession(configuration: config))
    }

    private func fixture(_ name: String) throws -> Data {
        try Data(contentsOf: XCTUnwrap(Bundle(for: Self.self).url(forResource: name, withExtension: "json")))
    }
}

private final class StubURLProtocol: URLProtocol {
    typealias Handler = (URLRequest) -> (Int, Data)
    static var handler: Handler?

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let handle = Self.handler, let url = request.url else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        let (status, data) = handle(request)
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
