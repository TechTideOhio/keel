# Changelog

All notable changes to `keel` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-10-31

### Added
- Initial release of `keel` (TideOS Eval Kit Tool 6).
- Deterministic trajectory scoring engine (tool precision, recall, F1, and LCS order alignment).
- Argument correctness evaluation (RFC 6901 JSON Pointers, required keys, regex matching, path scoping, and protocol compliance).
- Step count efficiency and cost/latency bug detection (flagging 14 calls when 3 would do).
- Error recovery state machine analyzer (verifying diagnostic/edit steps before retrying, bounding retries to 2 attempts).
- Multi-format trajectory ingest (native JSONL, Bounded Codex logs, Claude Code transcripts, harness runs).
- Stratified suite evaluation with fractional weights and SHA-256 cryptographic lockfile verification (`keel lock`, `keel verify`).
- 8-point repository hygiene and CI gate auditor (`keel repo`).
- Export to Mermaid sequence diagrams and reval-compatible test case directories (`keel export`).
