# Platform isolation parity

Parity means the same requested restrictions are either observed or refused on
each platform. It does not require the same kernel mechanism. Track filesystem
read, filesystem write, network, and process-tree ownership independently.
Approval never substitutes for OS enforcement. An unavailable required
restriction must not result in a host-mode launch.

| Slice | This branch | Next evidence required |
|---|---|---|
| Linux | Landlock is the reference for filesystem policy; stronger process and network claims remain tied to the qualified host and launch route. | Keep the existing managed-process, PTY and LSP qualification lanes; treat runner support and actual setup as different facts. |
| macOS | Adds a test-only Seatbelt candidate renderer; no production profile changes. | Native helper qualification on harmless fixture files, regular toolchain compatibility, then managed LSP lifecycle and refusal. |
| Windows | Adds a CLI-to-daemon named-pipe smoke test. It is not a security qualification and is not a full install or clean non-admin client-host test. | Qualify install and lifecycle on Windows 11; add ConPTY separately. Revisit isolation via an explicit architecture decision, not by weakening existing profiles. |

For the next macOS gate, obtain a native setup receipt and verify both allowed
workspace reads and OS-denied reads of synthetic files outside the grant.
Record the OS and architecture and run ordinary Git, Rust, Python and Node
workflows, with no change to the shipped profile during qualification. For
LSP, require a supervised duplex channel, stable scope across restarts and
cleanup on cancel.

A Linux guest worker is a separate Windows option, not native Win32 parity.
Its host mounts, interoperability, network and lifecycle need independent
qualification. Native Windows Required remains unavailable until a candidate
meets the existing admission gate; Job Objects and successful launches are
not evidence of filesystem or network confinement.
