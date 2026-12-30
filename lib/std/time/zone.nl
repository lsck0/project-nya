//! Local time: what a clock shows in a place, from the system's zone files, TZif, RFC 8536, or from a POSIX rule.
//!
//! ```nya
//! let berlin := zone.load("Europe/Berlin", memory)!;
//! let shown := berlin.local(context.clock.now()); // shown.civil, shown.kind.abbreviation
//! let starts := berlin.instant(.{ date, time = .{ hour = 9 } });
//! ```
scope zone;

const arena := scope "std/arena";
const build := scope "std/build";
const convert := scope "std/convert";
const file := scope "std/file";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const time := scope "std/time";

/// Where the system keeps its zones.
pub const DIRECTORY := "/usr/share/zoneinfo";

/// The largest zone file read. The real ones stay under 4 KiB.
pub const FILE_BYTES_MAX: u64 = 65536;

pub const NAME_BYTES_MAX: u64 = 64;

const SECONDS_PER_DAY: s64 = 86400;

/// One of the times a zone keeps, such as its summer time.
pub const Kind := struct {
    /// Ahead of UTC.
    offset_seconds: s32 = 0;
    is_daylight: b8 = false;
    abbreviation: String = "UTC";
};

const Transition := struct {
    /// Seconds since 1970 in UTC.
    at: s64;
    /// An index into `Zone.kinds`.
    kind: u8;
};

/// The default is UTC. What it points at lies in the arena it was loaded into.
pub const Zone := struct {
    name: String = "UTC";
    kinds: Slice(*Kind) = .{};
    transitions: Slice(*Transition) = .{};
    /// What holds after the last transition.
    rule: ?Rule = .none;
};

const Rule := struct {
    standard: Kind;
    daylight: ?Daylight = .none;
};

const Daylight := struct {
    kind: Kind;
    start: RuleDate;
    end: RuleDate;
};

const RuleDate := struct {
    day: RuleDay;
    /// After that day's midnight; it may be negative or past a day.
    seconds: s32 = 7200;
};

const RuleDay := union {
    /// 1 to 365, February 29 never counted.
    julian: u16;
    /// 0 to 365, February 29 counted.
    of_year: u16;
    /// The `week`th `weekday` of `month`, the fifth being the last. Sunday is 0.
    of_month: struct { month: u8; week: u8; weekday: u8; };
};

pub const Error := union {
    /// Not a zone's name: letters, digits, `_`, `-`, `+` and `.` between single slashes, no part starting with a dot.
    invalid_name;
    /// This is no TZif file, or one that contradicts itself.
    corrupt: String;
    /// Leap seconds, which an `Instant` does not count, or daylight time without the rule that says when.
    unsupported: String;
    too_large;
    out_of_memory;
    not_found: file.NotFound;
    failed: file.Failure;
};

/// What a clock shows.
pub const Local := struct {
    civil: time.Civil;
    kind: Kind;
};

/// The zone the system has by this name, `Europe/Berlin`.
pub const load := fn(name: String, memory: *mut arena.Arena) -> Result(Zone, Error) {
    if not name_is_valid(name) {
        return .error(.invalid_name);
    }
    // The path is only for opening the file.
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    return load_file(name, text.join_array(scratch, .{ DIRECTORY, "/", name })!, memory);
};

/// The zone this machine is set to: what `TZ` names or spells out, else `/etc/localtime`, else UTC.
pub const local := fn(memory: *mut arena.Arena) -> Result(Zone, Error) {
    if build.target.os == .windows {
        return .error(.unsupported("Windows keeps its zones in its registry"));
    }
    if let .some(setting) := context.environment.variable("TZ") {
        let name := text.strip_prefix(setting, ":").or(setting);
        if name == "" {
            return Zone.{};
        }
        if text.starts_with(name, "/") {
            return load_file(name, name, memory);
        }
        return switch load(name, memory) {
            case .value(found): { .value(found) };
            case .error(.not_found(_)), .error(.invalid_name): { from_rule(name, memory) };
            case .error(failure): { .error(failure) };
        };
    }
    return switch load_file("local", "/etc/localtime", memory) {
        case .error(.not_found(_)): { .value(.{}) };
        case found: { found };
    };
};

pub const load_file := fn(name: String, path: String, memory: *mut arena.Arena) -> Result(Zone, Error) {
    let mut opened := file.File.open(path)!;
    defer opened.close();
    // One byte more than fits, so a file that is too large differs from one that just fits. The room is scratch for this
    // call alone: a zone file is a few KiB, and the zone keeps a copy of what was read.
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let bytes := scratch.push_uninitialized(u8, FILE_BYTES_MAX + 1)!;
    let mut count: u64 = 0;
    while count < bytes.count limit iterations bytes.count {
        let taken := opened.read(bytes[count..])!;
        if taken == 0 {
            break;
        }
        count += taken;
    }
    if count > FILE_BYTES_MAX {
        return .error(.too_large);
    }
    return parse(name, memory.copy(bytes[..count])!, memory);
};

const Header := struct {
    utc_indicators: u32;
    standard_indicators: u32;
    leaps: u32;
    transitions: u32;
    kinds: u32;
    characters: u32;
};

const HEADER_BYTES: u64 = 44;
const KIND_BYTES: u64 = 6;

const u32_at := fn(bytes: Slice(*u8), at: u64) -> u32 {
    let mut value: u32 = 0;
    for index in u64.(0) .. 4 {
        value = (value << 8) | bytes[at + index];
    }
    return value;
};

const s32_at := fn(bytes: Slice(*u8), at: u64) -> s32 {
    return convert.from_bits(s32, u32_at(bytes, at));
};

const s64_at := fn(bytes: Slice(*u8), at: u64) -> s64 {
    return convert.from_bits(s64, (u64.(u32_at(bytes, at)) << 32) | u32_at(bytes, at + 4));
};

const header_at := fn(bytes: Slice(*u8), at: u64) -> ?Header {
    if at + HEADER_BYTES > bytes.count or bytes[at .. at + 4] != "TZif".bytes() {
        return .none;
    }
    let header: Header = .{
        utc_indicators = u32_at(bytes, at + 20),
        standard_indicators = u32_at(bytes, at + 24),
        leaps = u32_at(bytes, at + 28),
        transitions = u32_at(bytes, at + 32),
        kinds = u32_at(bytes, at + 36),
        characters = u32_at(bytes, at + 40),
    };
    let indicators_match := (header.utc_indicators == 0 or header.utc_indicators == header.kinds)
        and (header.standard_indicators == 0 or header.standard_indicators == header.kinds);
    return if indicators_match and header.kinds > 0 and header.characters > 0 { .some(header) } else { .none };
};

/// The bytes after a header, whose times are `time_bytes` wide.
const Header.data_bytes := fn(header: *Header, time_bytes: u64) -> u64 {
    return u64.(header.transitions) * (time_bytes + 1)
        + u64.(header.kinds) * KIND_BYTES
        + header.characters
        + u64.(header.leaps) * (time_bytes + 4)
        + header.standard_indicators
        + header.utc_indicators;
};

/// Reads the bytes of a TZif file, versions 1 to 4. They have to live as long as the zone.
pub const parse := fn(name: String, bytes: Slice(*u8), memory: *mut arena.Arena) -> Result(Zone, Error) {
    let .some(first) := header_at(bytes, 0) else {
        return .error(.corrupt("no TZif header"));
    };
    let version := bytes[4];
    let mut header := first;
    let mut data := HEADER_BYTES;
    let mut time_bytes: u64 = 4;
    if version != 0 {
        if version < '2' {
            return .error(.corrupt("an unknown version"));
        }
        // Everything stands a second time with 64 bit times, which is the half worth reading.
        let second_at := HEADER_BYTES + first.data_bytes(4);
        let .some(second) := header_at(bytes, second_at) else {
            return .error(.corrupt("no second header"));
        };
        header = second;
        data = second_at + HEADER_BYTES;
        time_bytes = 8;
    }
    if header.leaps > 0 {
        return .error(.unsupported("a zone that counts leap seconds"));
    }
    let footer := data + header.data_bytes(time_bytes);
    if footer > bytes.count {
        return .error(.corrupt("shorter than its header says"));
    }

    let kind_indices := data + header.transitions * time_bytes;
    let transitions := memory.push_uninitialized(Transition, header.transitions)!;
    for index in 0 .. transitions.count {
        let place := data + index * time_bytes;
        let at := if time_bytes == 8 { s64_at(bytes, place) } else { s64.(s32_at(bytes, place)) };
        let kind := bytes[kind_indices + index];
        if index > 0 and at <= transitions[index - 1].at {
            return .error(.corrupt("transitions out of order"));
        }
        if kind >= header.kinds {
            return .error(.corrupt("a transition to a time the file lacks"));
        }
        transitions[index] = .{ at, kind };
    }

    let kinds_start := kind_indices + header.transitions;
    let characters_start := kinds_start + header.kinds * KIND_BYTES;
    let characters := bytes[characters_start .. characters_start + header.characters];
    let kinds := memory.push_uninitialized(Kind, header.kinds)!;
    for index in 0 .. kinds.count {
        let place := kinds_start + index * KIND_BYTES;
        let offset_seconds := s32_at(bytes, place);
        let is_daylight := bytes[place + 4];
        let word := bytes[place + 5];
        if offset_seconds <= -SECONDS_PER_DAY or offset_seconds >= SECONDS_PER_DAY {
            return .error(.corrupt("an offset of a day or more"));
        }
        if is_daylight > 1 or word >= characters.count {
            return .error(.corrupt("a malformed time"));
        }
        let .some(length) := text.find(characters[word..], "\0".bytes()) else {
            return .error(.corrupt("an abbreviation without its end"));
        };
        let .value(abbreviation) := text.from_utf8(characters[word .. word + length]) else {
            return .error(.corrupt("an abbreviation that is no text"));
        };
        kinds[index] = .{ offset_seconds, is_daylight = is_daylight == 1, abbreviation };
    }

    let mut rule: ?Rule = .none;
    if version != 0 {
        if footer >= bytes.count or bytes[footer] != '\n' {
            return .error(.corrupt("no footer"));
        }
        let rest := bytes[footer + 1 .. bytes.count];
        let .some(length) := text.find(rest, "\n".bytes()) else {
            return .error(.corrupt("a footer without its end"));
        };
        // An empty one says that nothing is known, and the last time stays in force.
        if length > 0 {
            rule = .some(rule_read(rest[..length])!);
        }
    }
    return Zone.{ name = name.copy(memory)!, kinds, transitions, rule };
};

/// A zone from a POSIX `TZ` text, `CET-1CEST,M3.5.0,M10.5.0/3`. POSIX counts hours behind UTC, so Berlin has `-1`.
pub const from_rule := fn(rule: String, memory: *mut arena.Arena) -> Result(Zone, Error) {
    let name := rule.copy(memory)!;
    return Zone.{ name, rule = .some(rule_read(name.bytes())!) };
};

/// The time in force at `instant`.
pub const Zone.kind_at := fn(zone: *Zone, instant: time.Instant) -> Kind {
    return zone.kind_at_seconds(math.div_floor((instant - time.EPOCH).nanoseconds(), 1000000000));
};

const Zone.kind_at_seconds := fn(zone: *Zone, seconds: s64) -> Kind {
    let transitions := zone.transitions;
    if transitions.count > 0 and seconds < transitions[0].at {
        return zone.kinds[0];
    }
    if transitions.count == 0 or seconds >= transitions[transitions.count - 1].at {
        if let .some(rule) := zone.rule {
            return rule.kind_at(seconds);
        }
        if transitions.count == 0 {
            return if zone.kinds.count > 0 { zone.kinds[0] } else { .{} };
        }
    }
    // The last transition at or before `seconds`.
    let mut low: u64 = 0;
    let mut high := transitions.count - 1;
    while low < high limit iterations 64 {
        let middle := low + (high - low + 1) / 2;
        if transitions[middle].at <= seconds {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    return zone.kinds[transitions[low].kind];
};

/// What a clock in the zone shows at `instant`.
pub const Zone.local := fn(zone: *Zone, instant: time.Instant) -> Local {
    let kind := zone.kind_at(instant);
    return .{ civil = instant.at_offset(kind.offset_seconds), kind };
};

/// The seconds on either side of 1970 that an `Instant` spans.
const INSTANT_SECONDS_MAX: s64 = 9223372036;

/// The moment a clock in the zone shows `civil`: the earlier one where a clock set back shows it twice. A time that a
/// clock set forward skips is read with the offset before the change, so it lands as far past it. `.none` outside what
/// an `Instant` spans.
pub const Zone.instant := fn(zone: *Zone, civil: time.Civil) -> ?time.Instant {
    let wall := civil.seconds_since_epoch();
    // Two days are more than any offset. What follows needs days before and after `wall`, which the calendar's own ends
    // do not have.
    if math.abs(wall) > INSTANT_SECONDS_MAX + 2 * SECONDS_PER_DAY {
        return .none;
    }
    // A day to either side holds any one change, and no zone changes twice in two days.
    let before := zone.kind_at_seconds(wall - SECONDS_PER_DAY).offset_seconds;
    let after := zone.kind_at_seconds(wall + SECONDS_PER_DAY).offset_seconds;
    // The larger offset names the earlier moment.
    let candidates: s32[2] = .{ math.max(before, after), math.min(before, after) };
    for offset in candidates {
        if zone.kind_at_seconds(wall - *offset).offset_seconds == *offset {
            return civil.at_offset(*offset);
        }
    }
    return civil.at_offset(before);
};

const Rule.kind_at := fn(rule: *Rule, seconds: s64) -> Kind {
    let .some(daylight) := rule.daylight else {
        return rule.standard;
    };
    let days := math.div_floor(seconds + rule.standard.offset_seconds, SECONDS_PER_DAY);
    let year := time.Date.from_days(days).year;
    // Each change is written in the time in force just before it.
    let start := daylight.start.seconds_in(year) - rule.standard.offset_seconds;
    let end := daylight.end.seconds_in(year) - daylight.kind.offset_seconds;
    // Summer in the south spans the new year, so there it lies outside the two.
    let is_daylight := if start < end {
        seconds >= start and seconds < end
    } else {
        seconds < end or seconds >= start
    };
    return if is_daylight { daylight.kind } else { rule.standard };
};

/// Seconds since 1970 as a clock on the wall counts them.
const RuleDate.seconds_in := fn(date: *RuleDate, year: s32) -> s64 {
    let first := time.Date.{ year }.days();
    let days := switch date.day {
        case .julian(day): { first + day - 1 + (if day >= 60 and time.is_leap_year(year) { 1 } else { 0 }) };
        case .of_year(day): { first + day };
        case .of_month(place): {
            let month_first := time.Date.{ year, month = place.month };
            // `Weekday` counts from Monday.
            let first_weekday := (meta.enum_value(month_first.weekday()) + 1) % 7;
            let mut day := (place.weekday + 7 - first_weekday) % 7 + (place.week - 1) * 7;
            if day >= time.days_in_month(year, place.month) {
                day -= 7;
            }
            month_first.days() + day
        };
    };
    return days * SECONDS_PER_DAY + date.seconds;
};

const name_is_valid := fn(name: String) -> b8 {
    if name.count == 0 or name.count >= NAME_BYTES_MAX {
        return false;
    }
    for part in text.split(name, '/') {
        if part.count == 0 or text.starts_with(part, ".") {
            return false;
        }
        for byte in part.bytes() {
            let is_mark := *byte == '_' or *byte == '-' or *byte == '+' or *byte == '.';
            if not is_mark and not text.is_letter_or_digit(*byte) {
                return false;
            }
        }
    }
    return true;
};

const rule_read := fn(bytes: Slice(*u8)) -> Result(Rule, Error) {
    let mut reader: Reader = .{ bytes };
    let .some(rule) := reader.rule() else {
        return if reader.lacks_dates {
            .error(.unsupported("daylight time without its dates, as M3.5.0,M10.5.0/3"))
        } else {
            .error(.corrupt("no POSIX TZ rule"))
        };
    };
    return rule;
};

/// Reads a POSIX rule. Every function gives `.none` for what is not one.
const Reader := struct {
    bytes: Slice(*u8);
    at: u64 = 0;
    lacks_dates: b8 = false;
};

const Reader.is_done := fn(reader: *Reader) -> b8 {
    return reader.at == reader.bytes.count;
};

/// The byte that comes next, 0 at the end.
const Reader.next := fn(reader: *Reader) -> u8 {
    return if reader.is_done() { 0 } else { reader.bytes[reader.at] };
};

const Reader.take := fn(reader: *mut Reader, wanted: u8) -> b8 {
    let is_there := not reader.is_done() and reader.next() == wanted;
    if is_there {
        reader.at += 1;
    }
    return is_there;
};

const Reader.rule := fn(reader: *mut Reader) -> ?Rule {
    let standard_name := reader.abbreviation()?;
    let standard: Kind = .{ offset_seconds = -reader.seconds(24)?, abbreviation = standard_name };
    if reader.is_done() {
        return .some(.{ standard });
    }
    let mut kind: Kind = .{
        abbreviation = reader.abbreviation()?,
        is_daylight = true,
        offset_seconds = standard.offset_seconds + 3600,
    };
    if not reader.is_done() and reader.next() != ',' {
        kind.offset_seconds = -reader.seconds(24)?;
    }
    if reader.is_done() {
        reader.lacks_dates = true;
        return .none;
    }
    if not reader.take(',') {
        return .none;
    }
    let start := reader.date()?;
    if not reader.take(',') {
        return .none;
    }
    let end := reader.date()?;
    return if reader.is_done() { .some(.{ standard, daylight = .some(.{ kind, start, end }) }) } else { .none };
};

/// Three letters or more, or anything of letters, digits and signs between `<` and `>`.
const Reader.abbreviation := fn(reader: *mut Reader) -> ?String {
    let is_quoted := reader.take('<');
    let start := reader.at;
    while not reader.is_done() limit none {
        let byte := reader.next();
        let is_sign := byte == '+' or byte == '-';
        if not text.is_letter(byte) and not (is_quoted and (is_sign or text.is_digit(byte))) {
            break;
        }
        reader.at += 1;
    }
    let end := reader.at;
    if end - start < 3 or (is_quoted and not reader.take('>')) {
        return .none;
    }
    return switch text.from_utf8(reader.bytes[start .. end]) {
        case .value(word): { .some(word) };
        case .error(_): { .none };
    };
};

/// One to three digits.
const Reader.number := fn(reader: *mut Reader, least: u32, most: u32) -> ?u32 {
    let start := reader.at;
    let mut value: u32 = 0;
    while text.is_digit(reader.next()) and reader.at - start < 3 limit iterations 3 {
        value = value * 10 + (reader.next() - '0');
        reader.at += 1;
    }
    return if reader.at > start and value >= least and value <= most { .some(value) } else { .none };
};

/// `[+-]h[h[h]][:mm[:ss]]`.
const Reader.seconds := fn(reader: *mut Reader, hours_max: u32) -> ?s32 {
    let is_negative := reader.take('-');
    if not is_negative {
        _ = reader.take('+');
    }
    let mut total := reader.number(0, hours_max)? * 3600;
    let mut unit: u32 = 60;
    while unit > 0 and reader.take(':') limit iterations 2 {
        let start := reader.at;
        total += reader.number(0, 59)? * unit;
        if reader.at - start != 2 {
            return .none;
        }
        unit /= 60;
    }
    let seconds := convert.exact(s32, total);
    return .some(if is_negative { -seconds } else { seconds });
};

const Reader.date := fn(reader: *mut Reader) -> ?RuleDate {
    let day: RuleDay = if reader.take('J') {
        .julian(convert.exact(u16, reader.number(1, 365)?))
    } else if reader.take('M') {
        let month := convert.exact(u8, reader.number(1, 12)?);
        if not reader.take('.') {
            return .none;
        }
        let week := convert.exact(u8, reader.number(1, 5)?);
        if not reader.take('.') {
            return .none;
        }
        .of_month(.{ month, week, weekday = convert.exact(u8, reader.number(0, 6)?) })
    } else {
        .of_year(convert.exact(u16, reader.number(0, 365)?))
    };
    // RFC 8536 lets a change lie up to a week away from its day.
    let seconds := if reader.take('/') { reader.seconds(167)? } else { 7200 };
    return .some(.{ day, seconds });
};
