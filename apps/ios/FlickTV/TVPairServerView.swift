import SwiftUI

/// Pairs with a server by address and six-digit code, typed with the Siri
/// Remote's on-screen keyboard or a paired iPhone.
struct TVPairServerView: View {
    let store: LibraryStore
    let server: PairedServer?
    let paired: (PairedServer) -> Void
    @State private var address: String
    @State private var code = ""
    @State private var busy = false
    @State private var error: String?
    @FocusState private var focus: Field?

    enum Field { case address, code, pair }

    init(store: LibraryStore, server: PairedServer?, paired: @escaping (PairedServer) -> Void) {
        self.store = store
        self.server = server
        self.paired = paired
        // Set once here: the full-screen keyboard can make this view reappear.
        _address = State(initialValue: server?.address.label ?? "")
    }

    private var canPair: Bool { !busy && !address.isEmpty && code.count == 6 }

    /// Keep Menu from leaving while a pairing request is in flight.
    private var exitCommand: (() -> Void)? { busy ? {} : nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 40) {
            Text("Open a pairing code on the Flick server, then enter its address and the code shown there.")
                .foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 24) {
                TextField("Server address", text: $address, prompt: Text("flick.local:47117"))
                    .keyboardType(.URL)
                    .textContentType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.next)
                    .onSubmit { focus = .code }
                    .focused($focus, equals: .address)
                    .accessibilityIdentifier("server-address")
                TextField("Pairing code", text: $code, prompt: Text("6-digit code"))
                    .keyboardType(.numberPad)
                    .textContentType(.oneTimeCode)
                    .onSubmit { if canPair { focus = .pair } }
                    .focused($focus, equals: .code)
                    .accessibilityIdentifier("pairing-code")
            }
            .disabled(busy)
            if let error {
                Text(error)
                    .foregroundStyle(.red)
                    .accessibilityIdentifier("pairing-error")
            }
            HStack(spacing: 40) {
                Button("Pair", action: pair)
                    .disabled(!canPair)
                    .focused($focus, equals: .pair)
                    .accessibilityIdentifier("pair-server")
                if busy { ProgressView("Pairing…") }
            }
        }
        .frame(maxWidth: 1100, alignment: .leading)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .navigationTitle(server == nil ? String(localized: "Add Server") : String(localized: "Pair Again"))
        .defaultFocus($focus, address.isEmpty ? .address : .code)
        .onExitCommand(perform: exitCommand)
    }

    private func pair() {
        error = nil
        busy = true
        Task {
            do {
                let server = try await store.pair(address: address, code: code)
                busy = false
                paired(server)
            } catch {
                // Re-enable the fields before moving focus back to the code.
                busy = false
                self.error = error.localizedDescription
                focus = .code
            }
        }
    }
}
