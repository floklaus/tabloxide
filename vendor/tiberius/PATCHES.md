# Patches of tiberius 0.13.0

This folder is a copy of the crate `tiberius` 0.13.0 from crates.io, with one patch. The workspace uses it through `[patch.crates-io]` in the root `Cargo.toml`. The SQL Server connector is the only user.

The copy has only the files that the build needs. The examples, the tests, and the Docker files of the crate are not in it.

## Patch 1: the acknowledgement of a cancel

File: `src/client/connection.rs`, function `cancel_request`.

`Client::cancel_query` sends an Attention packet and then reads the tokens until the DONE token with the bit `DONE_ATTN`. The original code reads one message only. The server first ends the response of the cancelled request, and sends the acknowledgement in the next message. Thus the original code fails with "Never got a DONE token acknowledging the Attention signal", and the acknowledgement stays unread. After that, each query reads the answer of the query before it.

The patch reads the next message (a maximum of 16 messages) until it finds the acknowledgement. Before each message, it clears the end-of-message flag and the buffer, so that the token stream reads the new packets.

Remove this copy when a release of `tiberius` has a correct `cancel_query`.
