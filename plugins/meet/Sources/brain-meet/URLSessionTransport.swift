import Foundation
import MeetCore

/// The consent source answers where it was asked or not at all: a redirect is handed back as the
/// answer, which is not one that can be used.
private final class Stay: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest
    ) async -> URLRequest? { nil }
}

/// The one way brain meet reaches the network: the requests it is handed, to the consent source at
/// `base`, with no cookie, no cache and no redirect. `ConsentClient` holds each to its four seconds:
/// URLSession's own limit on the whole of a request fires up to a second late.
@Sendable func urlSessionTransport(_ base: URL) -> Transport {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.timeoutIntervalForResource = ConsentClient.limit
    configuration.httpShouldSetCookies = false
    configuration.httpCookieAcceptPolicy = .never
    configuration.urlCache = nil
    configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
    let session = URLSession(configuration: configuration, delegate: Stay(), delegateQueue: nil)
    return { asked in
        var request = URLRequest(url: base.appending(path: asked.path))
        request.httpMethod = asked.method
        request.httpShouldHandleCookies = false
        for (field, value) in asked.headers { request.setValue(value, forHTTPHeaderField: field) }
        request.httpBody = asked.body
        let (data, response) = try await session.data(for: request)
        guard let response = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        return (response.statusCode, data)
    }
}
