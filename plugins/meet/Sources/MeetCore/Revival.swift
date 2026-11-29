import Foundation

/// Starts one side again after a device change, and keeps trying until it works: a device that has
/// just appeared may not answer yet, and giving up would lose that side for the rest of the call.
/// Called, and stopped, on `queue`.
public final class Revival: @unchecked Sendable {
    private let queue: DispatchQueue
    private let delay: DispatchTimeInterval
    private var generation = 0

    public init(queue: DispatchQueue, delay: DispatchTimeInterval = .seconds(1)) {
        self.queue = queue
        self.delay = delay
    }

    /// Runs `attempt` now and again after each `delay` until it returns true. A later call takes
    /// over from an earlier one.
    public func revive(_ attempt: @escaping @Sendable () -> Bool) {
        generation += 1
        run(generation, attempt)
    }

    public func stop() {
        generation += 1
    }

    private func run(_ mine: Int, _ attempt: @escaping @Sendable () -> Bool) {
        guard mine == generation, !attempt() else { return }
        queue.asyncAfter(deadline: .now() + delay) { [weak self] in self?.run(mine, attempt) }
    }
}
