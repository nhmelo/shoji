import ShojiClient
import ShojiProtocol
import Testing

@testable import WorkspaceModel
@testable import WorkspaceUI

struct WorkspaceStatusTests {
    private let daemon = DaemonInfo(buildID: "0.1.0+aaaa", version: .current)

    private func pane(exit: WorkspaceModel.ExitStatus?) -> Pane {
        var wire = WirePane()
        wire.id = 1
        wire.size = .with {
            $0.rows = 1
            $0.columns = 1
        }
        var pane = Pane(wire)
        pane.exitStatus = exit
        return pane
    }

    @Test func aWorkingPaneOfTheSameBuildSaysNothing() {
        let status = WorkspaceStatus(
            connection: .connected(daemon), pane: pane(exit: nil), appBuildID: "0.1.0+aaaa")
        #expect(status.problem == nil && status.note == nil)
        #expect(WorkspaceStatus(connection: .connecting, pane: nil, appBuildID: "x").problem == nil)
    }

    @Test func aDifferentBuildIsANoteNotAProblem() {
        let status = WorkspaceStatus(
            connection: .connected(daemon), pane: nil, appBuildID: "0.1.0+bbbb")
        #expect(status.problem == nil)
        #expect(status.note == "The daemon is build 0.1.0+aaaa; this app is 0.1.0+bbbb.")
    }

    @Test func anUnreachableDaemonIsAProblemThatsRetried() {
        let error = DaemonClientError.unreachable(socket: "/s", reason: "no such file")
        let status = WorkspaceStatus(
            connection: .disconnected(error), pane: pane(exit: nil), appBuildID: "x")
        #expect(status.problem == "Can't reach the shoji daemon at /s: no such file. Trying again…")
    }

    @Test func aRefusalSaysTheBuildsDiffer() {
        let refusal = DaemonError(.with { $0.message = "protocol 2.0 isn't supported." })
        let status = WorkspaceStatus(
            connection: .disconnected(.refused(refusal)), pane: nil, appBuildID: "x")
        #expect(
            status.problem
                == "The shoji daemon refused this app: protocol 2.0 isn't supported. It's a different build."
        )
    }

    @Test func anEndedProgramSaysHowItEndedAndWhatToDo() {
        let exited = WorkspaceStatus(
            connection: .connected(daemon), pane: pane(exit: .code(2)), appBuildID: "0.1.0+aaaa")
        #expect(
            exited.problem
                == "The program exited with code 2. Close the pane with ⌘W, or choose File ▸ New Session to start another."
        )
        let killed = WorkspaceStatus(
            connection: .connected(daemon), pane: pane(exit: .signal(9)), appBuildID: "0.1.0+aaaa")
        #expect(killed.problem?.hasPrefix("The program was ended by signal 9.") == true)
    }
}
