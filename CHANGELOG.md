# Changelog

## [0.8.2](https://github.com/nickderobertis/oneanonymizer/compare/v0.8.1...v0.8.2) - 2027-01-01

### Fixed

- pass over an entry of a scanned directory that is no regular file ([#78](https://github.com/nickderobertis/oneanonymizer/pull/78))

## [0.8.1](https://github.com/nickderobertis/oneanonymizer/compare/v0.8.0...v0.8.1) - 2027-01-01

### Fixed

- *(replace)* pass over an untracked path that is no regular file ([#76](https://github.com/nickderobertis/oneanonymizer/pull/76))

## [0.8.0](https://github.com/nickderobertis/oneanonymizer/compare/v0.7.0...v0.8.0) - 2026-12-31

### Added

- *(scan)* read several texts at once, and many small texts as cheaply as a few large ones ([#74](https://github.com/nickderobertis/oneanonymizer/pull/74))

## [0.7.0](https://github.com/nickderobertis/oneanonymizer/compare/v0.6.0...v0.7.0) - 2026-12-30

### Added

- *(review)* read all the text of a git range in portions and show nothing was left unread ([#72](https://github.com/nickderobertis/oneanonymizer/pull/72))

## [0.6.0](https://github.com/nickderobertis/oneanonymizer/compare/v0.5.0...v0.6.0) - 2026-12-30

### Added

- *(replace)* give one replacement map fake names for thousands of people ([#70](https://github.com/nickderobertis/oneanonymizer/pull/70))

## [0.5.0](https://github.com/nickderobertis/oneanonymizer/compare/v0.4.0...v0.5.0) - 2026-12-29

### Added

- *(ignores)* exempt a known value by name, and keep a word finding to one line and one whole number ([#68](https://github.com/nickderobertis/oneanonymizer/pull/68))

## [0.4.0](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.10...v0.4.0) - 2026-12-29

### Added

- *(known-values)* match a step's known values only as whole words, from a list of its own ([#66](https://github.com/nickderobertis/oneanonymizer/pull/66))

## [0.3.10](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.9...v0.3.10) - 2026-12-28

### Other

- updated the following local packages: oneanonymizer

## [0.3.9](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.8...v0.3.9) - 2026-12-25

### Fixed

- *(presidio)* work from a read-only install and report a crashed plugin's stderr ([#62](https://github.com/nickderobertis/oneanonymizer/pull/62))

## [0.3.8](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.7...v0.3.8) - 2026-12-24

### Other

- updated the following local packages: oneanonymizer

## [0.3.7](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.6...v0.3.7) - 2026-12-24

### Other

- updated the following local packages: oneanonymizer

## [0.3.6](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.5...v0.3.6) - 2026-12-24

### Other

- updated the following local packages: oneanonymizer

## [0.3.5](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.4...v0.3.5) - 2026-12-24

### Fixed

- *(detect)* never take an appointment time for an address or a structural key for a name ([#54](https://github.com/nickderobertis/oneanonymizer/pull/54))

## [0.3.4](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.3...v0.3.4) - 2026-12-24

### Other

- updated the following local packages: oneanonymizer

## [0.3.3](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.2...v0.3.3) - 2026-12-24

### Other

- updated the following local packages: oneanonymizer

## [0.3.2](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.1...v0.3.2) - 2026-12-24

### Fixed

- *(detect)* mask accepted fakes in scan, keep timestamps and spoken values whole, and leave weekdays, titles and greetings as written ([#46](https://github.com/nickderobertis/oneanonymizer/pull/46))

## [0.3.1](https://github.com/nickderobertis/oneanonymizer/compare/v0.3.0...v0.3.1) - 2026-12-23

### Fixed

- *(detect)* widen findings to whole words so replace never splits a name ([#43](https://github.com/nickderobertis/oneanonymizer/pull/43))

## [0.3.0](https://github.com/nickderobertis/oneanonymizer/compare/v0.2.1...v0.3.0) - 2026-12-23

### Added

- *(detect)* find dates, digit strings and spellings spoken in transcripts ([#41](https://github.com/nickderobertis/oneanonymizer/pull/41))

## [0.2.1](https://github.com/nickderobertis/oneanonymizer/compare/v0.2.0...v0.2.1) - 2026-12-21

### Other

- updated the following local packages: oneanonymizer

## [0.2.0](https://github.com/nickderobertis/oneanonymizer/compare/v0.1.2...v0.2.0) - 2026-12-21

### Added

- *(replace)* replace what a scan finds, by configuration or a custom script ([#35](https://github.com/nickderobertis/oneanonymizer/pull/35))

## [0.1.2](https://github.com/nickderobertis/oneanonymizer/compare/v0.1.1...v0.1.2) - 2026-12-13

### Fixed

- *(release)* release oneanonymizer-cli when a bundled plugin changes ([#32](https://github.com/nickderobertis/oneanonymizer/pull/32))
- *(presidio)* scan text longer than the spaCy pipeline limit in overlapping pieces ([#30](https://github.com/nickderobertis/oneanonymizer/pull/30))

## [0.1.1](https://github.com/nickderobertis/oneanonymizer/compare/v0.1.0...v0.1.1) - 2026-12-11

### Other

- updated the following local packages: oneanonymizer

## 0.1.0

- Initial workflow CLI, isolated plugin protocol, built-ins and reviewed ignores.
