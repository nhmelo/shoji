import ShojiProtocol
import Testing

@testable import ShojiClient

@Suite struct EventMailboxTests {
    private let mailbox = EventMailbox()

    private func update(
        pane: UInt64, rows: [(UInt32, String)], columns: UInt32 = 80, cursorColumn: UInt32 = 0
    ) -> DaemonEvent {
        .screenUpdated(
            .with {
                $0.paneID = pane
                $0.size = .with {
                    $0.rows = 24
                    $0.columns = columns
                }
                $0.rows = rows.map { index, text in
                    .with {
                        $0.index = index
                        $0.row = .with { $0.text = text }
                    }
                }
                $0.cursor = .with { $0.position = .with { $0.column = cursorColumn } }
            })
    }

    private func title(pane: UInt64, _ title: String) -> DaemonEvent {
        .titleChanged(
            .with {
                $0.paneID = pane
                $0.title = title
            })
    }

    /// Takes what's waiting without ending the mailbox.
    private func waiting(_ count: Int) async -> [DaemonEvent] {
        var events: [DaemonEvent] = []
        for _ in 0..<count {
            if let event = await mailbox.next() { events.append(event) }
        }
        return events
    }

    @Test func waitingScreenUpdatesOfAPaneMergeIntoTheLatestOfEveryRow() async {
        mailbox.post(update(pane: 1, rows: [(0, "a"), (1, "b")], cursorColumn: 1))
        mailbox.post(update(pane: 1, rows: [(1, "B"), (5, "f")], cursorColumn: 2))
        let events = await waiting(1)
        let expected = update(pane: 1, rows: [(0, "a"), (1, "B"), (5, "f")], cursorColumn: 2)
        #expect(events == [expected])
    }

    @Test func aScreenUpdateWithANewSizeReplacesTheWaitingOne() async {
        mailbox.post(update(pane: 1, rows: [(0, "old"), (3, "old")]))
        mailbox.post(update(pane: 1, rows: [(0, "new")], columns: 100))
        #expect(await waiting(1) == [update(pane: 1, rows: [(0, "new")], columns: 100)])
    }

    @Test func eachPaneKeepsItsPlaceAndItsLatestTitle() async {
        mailbox.post(update(pane: 1, rows: [(0, "one")]))
        mailbox.post(title(pane: 2, "first"))
        mailbox.post(update(pane: 2, rows: [(0, "two")]))
        mailbox.post(title(pane: 2, "second"))
        mailbox.post(update(pane: 1, rows: [(1, "more")]))
        #expect(
            await waiting(3) == [
                update(pane: 1, rows: [(0, "one"), (1, "more")]),
                title(pane: 2, "second"),
                update(pane: 2, rows: [(0, "two")]),
            ])
    }

    @Test func losingTheDaemonDropsThePaneEventsStillWaiting() async {
        let connected = DaemonEvent.connected(DaemonInfo(buildID: "b", version: .current))
        mailbox.post(connected)
        mailbox.post(update(pane: 1, rows: [(0, "gone")]))
        mailbox.post(.paneExited(.with { $0.paneID = 1 }))
        mailbox.post(.disconnected(.notConnected))
        #expect(await waiting(2) == [connected, .disconnected(.notConnected)])
    }

    @Test func aWaitingConsumerGetsTheNextEventAtOnce() async {
        await confirmation { received in
            let consumer = Task {
                if await mailbox.next() == title(pane: 1, "hi") { received() }
            }
            // The consumer may not be waiting yet; either way it gets the event.
            mailbox.post(title(pane: 1, "hi"))
            await consumer.value
        }
    }

    @Test func finishingDropsWhatsWaitingAndEndsTheEvents() async {
        mailbox.post(title(pane: 1, "never seen"))
        mailbox.finish()
        #expect(await mailbox.next() == nil)
        mailbox.post(title(pane: 1, "after the end"))
        #expect(await mailbox.next() == nil)
    }

    @Test func aCancelledConsumerStopsWaiting() async {
        let consumer = Task { await mailbox.next() }
        consumer.cancel()
        #expect(await consumer.value == nil)
        mailbox.post(title(pane: 1, "kept"))
        #expect(await mailbox.next() == title(pane: 1, "kept"))
    }
}
