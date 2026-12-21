//! X.509 path validation for S/MIME signers (`rustls-webpki`) against
//! caller-supplied trust anchors: the Linux backend's engine.
//!
//! Stage 3d (threestrands-u2z.9) fills this in. It compiles on Linux and
//! under `cfg(test)` everywhere, so its tests run on every platform.
