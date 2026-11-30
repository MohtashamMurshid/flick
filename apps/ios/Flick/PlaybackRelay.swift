import Foundation
import Network

/// AVKit manages its own HTTP requests. Serve a single video on loopback and
/// attach authorization to the upstream requests, including HLS segments.
// The listener, connection table and header reads are confined to queue.
final class PlaybackRelay: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "Flick.PlaybackRelay")
    private let prefix = "/\(UUID().uuidString)/"
    private let client: RemoteClient
    private let id: String
    private let quality: RemoteQuality
    private let report: @Sendable (RemoteError) -> Void
    private var connections: [ObjectIdentifier: NWConnection] = [:]

    init(client: RemoteClient, id: String, quality: RemoteQuality, report: @escaping @Sendable (RemoteError) -> Void) throws {
        self.client = client
        self.id = id
        self.quality = quality
        self.report = report
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
    }

    func start() async throws -> URL {
        try await withCheckedThrowingContinuation { continuation in
            queue.async { [self] in
                self.listener.newConnectionHandler = { [weak self] in self?.accept($0) }
                self.listener.stateUpdateHandler = { [weak self] state in
                    guard let self else { return }
                    switch state {
                    case .ready:
                        self.listener.stateUpdateHandler = nil
                        guard let port = self.listener.port else {
                            continuation.resume(throwing: RemoteError.invalidResponse)
                            return
                        }
                        let file = self.quality == .original ? "media" : "index.m3u8"
                        continuation.resume(returning: URL(string: "http://127.0.0.1:\(port.rawValue)\(self.prefix)\(file)")!)
                    case .failed(let error):
                        self.listener.stateUpdateHandler = nil
                        continuation.resume(throwing: error)
                    case .cancelled:
                        self.listener.stateUpdateHandler = nil
                        continuation.resume(throwing: CancellationError())
                    default: break
                    }
                }
                self.listener.start(queue: self.queue)
            }
        }
    }

    func stop() {
        queue.async {
            self.listener.cancel()
            for connection in self.connections.values { connection.cancel() }
            self.connections.removeAll()
        }
    }

    private func accept(_ connection: NWConnection) {
        guard connections.count < 16 else {
            connection.cancel()
            return
        }
        let key = ObjectIdentifier(connection)
        connections[key] = connection
        connection.stateUpdateHandler = { [weak self, weak connection] state in
            switch state {
            case .failed: connection?.cancel()
            case .cancelled: self?.connections.removeValue(forKey: key)
            default: break
            }
        }
        connection.start(queue: queue)
        readHeader(from: connection, pending: Data())
        queue.asyncAfter(deadline: .now() + 10) { [weak self, weak connection] in
            guard let connection, self?.readingHeaders.remove(key) != nil else { return }
            connection.cancel()
        }
    }

    private var readingHeaders = Set<ObjectIdentifier>()

    private func readHeader(from connection: NWConnection, pending: Data) {
        let key = ObjectIdentifier(connection)
        readingHeaders.insert(key)
        connection.receive(minimumIncompleteLength: 1, maximumLength: 8192) { [weak self, weak connection] bytes, _, ended, error in
            guard let self, let connection else { return }
            var data = pending
            if let bytes { data.append(bytes) }
            if data.count > 8192 || error != nil {
                self.readingHeaders.remove(key)
                connection.cancel()
            } else if let end = data.range(of: Data("\r\n\r\n".utf8)) {
                self.readingHeaders.remove(key)
                self.forward(String(decoding: data[..<end.lowerBound], as: UTF8.self), on: connection)
            } else if ended {
                self.readingHeaders.remove(key)
                connection.cancel()
            } else {
                self.readHeader(from: connection, pending: data)
            }
        }
    }

    private func forward(_ header: String, on connection: NWConnection) {
        let lines = header.components(separatedBy: "\r\n")
        let requestLine = lines[0].split(separator: " ")
        guard requestLine.count == 3, requestLine[0] == "GET" || requestLine[0] == "HEAD",
              requestLine[1].hasPrefix(prefix) else {
            Self.reject(connection, status: 404)
            return
        }
        let file = String(requestLine[1].dropFirst(prefix.count))
        guard quality == .original ? file == "media" : Self.isHLSFile(file) else {
            Self.reject(connection, status: 404)
            return
        }
        guard let token = client.token else {
            report(.unpaired)
            Self.reject(connection, status: 401)
            return
        }
        var request = URLRequest(url: client.mediaURL(id: id, quality: quality, file: file))
        request.httpMethod = String(requestLine[0])
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
        for line in lines.dropFirst() {
            let pair = line.split(separator: ":", maxSplits: 1)
            guard pair.count == 2 else { continue }
            switch pair[0].lowercased() {
            case "range": request.setValue(pair[1].trimmingCharacters(in: .whitespaces), forHTTPHeaderField: "Range")
            case "if-range": request.setValue(pair[1].trimmingCharacters(in: .whitespaces), forHTTPHeaderField: "If-Range")
            default: break
            }
        }
        RelayTransfer(connection: connection, report: report).start(request)
    }

    private static func isHLSFile(_ file: String) -> Bool {
        if file == "index.m3u8" || file == "init.mp4" { return true }
        return file.hasSuffix(".m4s") && UInt32(file.dropLast(4)) != nil
    }

    fileprivate static func reject(_ connection: NWConnection, status: Int) {
        let header = "HTTP/1.1 \(status) Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        connection.send(content: Data(header.utf8), completion: .contentProcessed { _ in connection.cancel() })
    }
}

/// URLSession feeds bounded chunks. Wait on this transfer's own delegate queue
/// until Network accepts each chunk so slow seeks cannot queue the whole file.
private final class RelayTransfer: NoRedirects, URLSessionDataDelegate {
    private let connection: NWConnection
    private let report: @Sendable (RemoteError) -> Void
    private var sentHeaders = false
    private var failureStatus: Int?
    private var failureBody = Data()

    init(connection: NWConnection, report: @escaping @Sendable (RemoteError) -> Void) {
        self.connection = connection
        self.report = report
    }

    func start(_ request: URLRequest) {
        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.timeoutIntervalForRequest = 60
        config.timeoutIntervalForResource = 60 * 60
        let session = URLSession(configuration: config, delegate: self, delegateQueue: nil)
        session.dataTask(with: request).resume()
        session.finishTasksAndInvalidate()
    }

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        guard let response = response as? HTTPURLResponse else {
            completionHandler(.cancel)
            return
        }
        let code = response.statusCode
        let headers = ["Content-Type", "Content-Length", "Content-Range", "Accept-Ranges", "ETag", "Last-Modified"]
        var header = "HTTP/1.1 \(code) \(HTTPURLResponse.localizedString(forStatusCode: code))\r\nConnection: close\r\n"
        for field in headers {
            if let value = response.value(forHTTPHeaderField: field), !value.contains(where: \.isNewline) {
                header += "\(field): \(value)\r\n"
            }
        }
        if code == 401 || code == 409 || code == 429 || code >= 500 { failureStatus = code }
        sentHeaders = send(Data((header + "\r\n").utf8))
        completionHandler(sentHeaders ? .allow : .cancel)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        if failureStatus != nil, failureBody.count < 4096 {
            failureBody.append(data.prefix(4096 - failureBody.count))
        }
        if !send(data) { dataTask.cancel() }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        if let status = failureStatus {
            report(RemoteClient.responseError(status: status, data: failureBody))
        }
        if let error, !sentHeaders, (error as? URLError)?.code != .cancelled {
            report(.unavailable)
            PlaybackRelay.reject(connection, status: 502)
        } else {
            connection.cancel()
        }
    }

    private func send(_ data: Data) -> Bool {
        let sent = DispatchSemaphore(value: 0)
        let result = SendResult()
        connection.send(content: data, completion: .contentProcessed { error in
            result.success = error == nil
            sent.signal()
        })
        return sent.wait(timeout: .now() + 20) == .success && result.success
    }

    // The semaphore publishes the result to the delegate queue before it reads it.
    private final class SendResult: @unchecked Sendable {
        var success = false
    }
}
