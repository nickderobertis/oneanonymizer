# Changelog

## [0.8.2](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.8.1...oneanonymizer-v0.8.2) - 2027-01-01

### Fixed

- pass over an entry of a scanned directory that is no regular file ([#78](https://github.com/nickderobertis/oneanonymizer/pull/78))

## [0.8.1](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.8.0...oneanonymizer-v0.8.1) - 2027-01-01

### Fixed

- *(replace)* pass over an untracked path that is no regular file ([#76](https://github.com/nickderobertis/oneanonymizer/pull/76))

## [0.8.0](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.7.0...oneanonymizer-v0.8.0) - 2026-12-31

### Added

- *(scan)* read several texts at once, and many small texts as cheaply as a few large ones ([#74](https://github.com/nickderobertis/oneanonymizer/pull/74))

## [0.7.0](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.6.0...oneanonymizer-v0.7.0) - 2026-12-30

### Added

- *(review)* read all the text of a git range in portions and show nothing was left unread ([#72](https://github.com/nickderobertis/oneanonymizer/pull/72))

## [0.6.0](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.5.0...oneanonymizer-v0.6.0) - 2026-12-30

### Added

- *(replace)* give one replacement map fake names for thousands of people ([#70](https://github.com/nickderobertis/oneanonymizer/pull/70))

## [0.5.0](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.4.0...oneanonymizer-v0.5.0) - 2026-12-29

### Added

- *(ignores)* exempt a known value by name, and keep a word finding to one line and one whole number ([#68](https://github.com/nickderobertis/oneanonymizer/pull/68))

## [0.4.0](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.10...oneanonymizer-v0.4.0) - 2026-12-29

### Added

- *(known-values)* match a step's known values only as whole words, from a list of its own ([#66](https://github.com/nickderobertis/oneanonymizer/pull/66))

## [0.3.10](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.9...oneanonymizer-v0.3.10) - 2026-12-28

### Fixed

- *(map)* redraw a fake that comes to contain a value the map learns later ([#64](https://github.com/nickderobertis/oneanonymizer/pull/64))

## [0.3.9](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.8...oneanonymizer-v0.3.9) - 2026-12-25

### Fixed

- *(presidio)* work from a read-only install and report a crashed plugin's stderr ([#62](https://github.com/nickderobertis/oneanonymizer/pull/62))

## [0.3.8](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.7...oneanonymizer-v0.3.8) - 2026-12-24

### Fixed

- *(files)* never read an untracked symbolic link to a directory as a file ([#60](https://github.com/nickderobertis/oneanonymizer/pull/60))

## [0.3.7](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.6...oneanonymizer-v0.3.7) - 2026-12-24

### Fixed

- *(replace)* draw a fake again when the scan after replacing labels it ([#58](https://github.com/nickderobertis/oneanonymizer/pull/58))

## [0.3.6](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.5...oneanonymizer-v0.3.6) - 2026-12-24

### Fixed

- *(replace)* never give a fake email a family name that is a real value of the run ([#56](https://github.com/nickderobertis/oneanonymizer/pull/56))

## [0.3.5](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.4...oneanonymizer-v0.3.5) - 2026-12-24

### Fixed

- *(detect)* never take an appointment time for an address or a structural key for a name ([#54](https://github.com/nickderobertis/oneanonymizer/pull/54))

## [0.3.4](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.3...oneanonymizer-v0.3.4) - 2026-12-24

### Fixed

- *(replace)* accept a name finding made only of fakes and listed filler words ([#52](https://github.com/nickderobertis/oneanonymizer/pull/52))

## [0.3.3](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.2...oneanonymizer-v0.3.3) - 2026-12-24

### Fixed

- *(detect)* replace lowercase names, and drop file name extensions and words that name no one from name findings ([#50](https://github.com/nickderobertis/oneanonymizer/pull/50))

## [0.3.2](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.1...oneanonymizer-v0.3.2) - 2026-12-24

### Fixed

- *(detect)* mask accepted fakes in scan, keep timestamps and spoken values whole, and leave weekdays, titles and greetings as written ([#46](https://github.com/nickderobertis/oneanonymizer/pull/46))

## [0.3.1](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.3.0...oneanonymizer-v0.3.1) - 2026-12-23

### Fixed

- *(detect)* widen findings to whole words so replace never splits a name ([#43](https://github.com/nickderobertis/oneanonymizer/pull/43))

## [0.3.0](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.2.1...oneanonymizer-v0.3.0) - 2026-12-23

### Added

- *(detect)* find dates, digit strings and spellings spoken in transcripts ([#41](https://github.com/nickderobertis/oneanonymizer/pull/41))

## [0.2.1](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.2.0...oneanonymizer-v0.2.1) - 2026-12-21

### Fixed

- *(replace)* treat a phone number's country code as part of the number ([#38](https://github.com/nickderobertis/oneanonymizer/pull/38))

## [0.2.0](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.1.1...oneanonymizer-v0.2.0) - 2026-12-21

### Added

- *(replace)* replace what a scan finds, by configuration or a custom script ([#35](https://github.com/nickderobertis/oneanonymizer/pull/35))

## [0.1.1](https://github.com/nickderobertis/oneanonymizer/compare/oneanonymizer-v0.1.0...oneanonymizer-v0.1.1) - 2026-12-11

### Fixed

- *(plugins)* prove plugin isolation on macOS and Windows as on Linux ([#15](https://github.com/nickderobertis/oneanonymizer/pull/15))

## 0.1.0

- Initial SDK for workflow execution, settings, plugin lifecycle and versioned schemas.
