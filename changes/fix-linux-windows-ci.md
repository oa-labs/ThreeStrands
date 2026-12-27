### Fixed
- On Linux, `threestrands` commands now report `connection_closed` with recovery guidance when the daemon drops the connection without a clean close, instead of a raw "Connection reset by peer" error.
