//! A form from a struct: one field for each of its fields, in their order, with the bounds, the unit and the help that
//! stand beside them where they are declared.
//!
//! ```nya
//! const Booking := struct {
//!     #form.Field.{ label = "Guest", placeholder = "Name on the door" }
//!     #validate.Field.{ length_min = 1, length_max = 40 }
//!     guest: text.Fixed(160) = .{};
//!     /// Children count too.
//!     #form.Field.{ label = "Seats" }
//!     #validate.Field.{ minimum = 1, maximum = 12 }
//!     seats: u32 = 2;
//!     #form.Field.{ label = "Send me the newsletter" }
//!     newsletter: b8 = false;
//! };
//!
//! interface.form(&mut booking, &submit);
//! if interface.submit("Book", &booking, &mut submit) {
//!     book(&booking);
//! }
//! ```
//!
//! | a field of type | is shown as |
//! | --- | --- |
//! | `b8` | a checkbox |
//! | an integer or a float | a number field, or a slider where the tag asks for one |
//! | an enum | a dropdown of its names |
//! | `text.Fixed`, `text.Buffer` | a text field |
//! | `Color` | a colour picker |
//! | `time.Date` | a date with its calendar |
//! | `math.Quaternion`, an `f32x3` that the tag calls angles | yaw, pitch and roll in degrees |
//! | another `f32` vector | a number for each lane |
//! | a struct | its own fields under its label, `DEPTH_MAX` deep |
//!
//! What is `#secret`, or stands below something that is, is typed as text and shown in stars, a number and a date too.
//! Any other kind cannot be written unseen: it stays a row that says it is hidden, the form does not hold its rules
//! against anyone, and the log names it once.
//!
//! In the place of anything else, an option, a union, a list, stands a row that names the field and its type, so nothing
//! is missing unseen; `is_hidden` takes it away. The bounds are those `std/http` holds a request to and `std/validate`
//! any other value, so one struct states them for the form and for the server.
scope form;

const convert := scope "std/convert";
const edit := scope "engine/ui/edit";
const entry := scope "engine/ui/entry";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const overlay := scope "engine/ui/overlay";
const present := scope "engine/ui/present";
const text := scope "std/text";
const time := scope "std/time";
const transform := scope "std/math/transform";
const ui := scope "engine/ui";
const validate := scope "std/validate";
const .{ secret } := scope "std/text";
const .{ Color } := scope "std/color";

const Interface := ui.Interface;

/// Structs in structs that a form shows. A row in the place of a deeper one says so.
pub const DEPTH_MAX: u32 = 4;
/// Stands for a value that is not to be seen and cannot be edited unseen.
const MASKED := "hidden";
/// Of a text whose rules name no most.
const LENGTH_MAX: u64 = 1024;

/// Whole numbers past it have no `f64` of their own.
const WHOLE_MAX: f64 = 0x1p53;
/// Arrows and drags cross a range in this many steps.
const RANGE_STEPS: f64 = 20.0;
const FLOAT_DECIMALS: u64 = 2;

const ANGLE_LIMIT: f64 = 360.0;
const ANGLE_STEP: f64 = 15.0;
const ANGLES: String[3] = .{ "yaw", "pitch", "roll" };
const LANES: String[4] = .{ "x", "y", "z", "w" };

/// A tag on a field, for what its name and its type do not say.
pub const Field := struct {
    /// The field's name, `seats_free` read as "seats free", without one.
    label: String = "";
    /// Shown beside the field while the pointer or the keys rest on it. The field's documentation without one.
    help: String = "";
    placeholder: String = "";
    unit: String = "";
    /// 0 for one that fits the bounds.
    step: f64 = 0.0;
    /// Of a float.
    decimals: u64 = FLOAT_DECIMALS;
    look: Look = .automatic;
    is_hidden: b8 = false;
} requires step >= 0.0 and decimals <= edit.DECIMALS_MAX;

pub const Look := enum u8 {
    automatic;
    /// For a number with both bounds.
    slider;
    /// For an `f32x3` of pitch, yaw and roll in radians.
    angles;
};

/// How far the sending of a form is, the program's from pass to pass.
pub const Submit := struct {
    /// Every field that breaks a rule says so from here on, and not only those that hold something.
    is_attempted: b8 = false;
    /// The program is sending it, so the button waits.
    is_pending: b8 = false;
};

/// The first field that breaks a rule.
pub const Broken := struct {
    label: String;
    /// "has to be at least 1".
    message: String;
};

/// The fields of `value`. True in the pass that changed one.
pub const Interface.form := fn(
    interface: *mut Interface($State, $presenter),
    value: *mut $T,
    site: meta.Location = meta.caller(),
) -> b8
requires meta.kind(T) is .struct
{
    return interface.form(value, &.{}, site);
};

/// After the first `submit` every field that breaks a rule says so.
pub const Interface.form := fn(
    interface: *mut Interface($State, $presenter),
    value: *mut $T,
    submit: *Submit,
    site: meta.Location = meta.caller(),
) -> b8
requires meta.kind(T) is .struct
{
    let around := interface.identity();
    interface.identity_set(interface.id("form", site));
    let has_changed := interface.fields(value, submit.is_attempted, is_secret(T), 0);
    interface.identity_set(around);
    return has_changed;
};

/// The button of a form, and under it what is still wrong. True in the pass that pressed it with every rule kept.
pub const Interface.submit := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    value: *$T,
    submit: *mut Submit,
    site: meta.Location = meta.caller(),
) -> b8
requires meta.kind(T) is .struct
{
    let mut is_pressed: b8 = false;
    // Named by its label, so the button keeps its id whether it waits or not.
    if interface.panel_begin(label, .{ direction = .row, is_frameless = true, align = .center }, site) {
        let is_pending := submit.is_pending;
        interface.disabled(
            is_pending,
            fn[label, mut is_pressed](interface) {
                is_pressed = interface.button(label);
            },
        );
        if is_pending {
            interface.spinner();
        }
        interface.panel_end();
    }
    submit.is_attempted = submit.is_attempted or is_pressed;
    if submit.is_attempted and let .some(broken) := broken_in(value, is_secret(T), 0) {
        interface.field_error(f"{broken.label} {broken.message}");
        return false;
    }
    return is_pressed;
};

/// What is wrong with the field above, in the colour of danger.
pub const Interface.field_error := fn(interface: *mut Interface($State, $presenter), message: String) {
    interface.panel(
        "error",
        .{ is_frameless = true, is_announced = true, role = .small, overflow = .wrap },
        fn[message](interface) {
            interface.label(message, interface.look().style.danger);
        },
    );
};

/// Told by its label, where `validate.first` gives a path.
const broken_in := fn(value: *$T, is_masked: b8, depth: u32) -> ?Broken
limit depth DEPTH_MAX + 1
{
    if depth == DEPTH_MAX {
        return .none;
    }
    unroll for field in meta.fields(T) {
        const FIELD := meta.tag_find(field, Field).or(.{});
        const RULES := validate.rules_of(field);
        const LABEL := label_of(field.name, &FIELD);
        // In place: a text field of several KB is not copied out, and a group is walked where it lies.
        let held := meta.field_pointer(value, field);
        let is_field_masked := is_masked or is_masked_field(field);
        if FIELD.is_hidden or (is_field_masked and not is_group(field.type) and not is_typed(field.type)) {
            // Nobody could mend it in the form.
        } else if is_group(field.type) {
            if let .some(broken) := broken_in(held, is_field_masked, depth + 1) {
                return .some(broken);
            }
        } else if let .some(message) := validate.problem(held, RULES, is_field_masked) {
            return .some(.{ label = LABEL, message });
        }
    }
    return .none;
};

// Fields.

/// Compile time, once per field: the name with its underscores read as spaces, where the tag gives no label.
const label_of := fn(name: String, tagged: *Field) -> String {
    return if tagged.label != "" { tagged.label } else { text.replace(context.temporary, name, "_", " ").or(name) };
};

/// A struct that is no value of its own to a form.
const is_group := fn(T: type) -> b8 {
    return validate.has_fields(T) and T != Color and T != time.Date and T != math.Quaternion;
};

const is_text := fn(T: type) -> b8 {
    return T == text.Buffer or meta.generic(T) == text.Fixed;
};

/// What can be written unseen, as stars.
const is_typed := fn(T: type) -> b8 {
    return is_text(T) or is_number(T) or T == time.Date;
};

/// A `#secret` hides all that stands below it, so what a struct holds is as secret as the struct.
const is_masked_field := fn(field: meta.FieldInfo) -> b8 {
    return meta.tag_find(field, secret) is .some(_) or is_secret(field.type);
};

const is_secret := fn(T: type) -> b8 {
    return meta.tag_find(T, secret) is .some(_);
};

const is_number := fn(T: type) -> b8 {
    return meta.kind(T) is .integer or meta.kind(T) is .float;
};

const Interface.fields := fn(
    interface: *mut Interface($State, $presenter),
    value: *mut $T,
    is_attempted: b8,
    is_masked: b8,
    depth: u32,
) -> b8
limit depth DEPTH_MAX + 1
{
    let mut has_changed: b8 = false;
    let around := interface.identity();
    unroll for field in meta.fields(T) {
        const FIELD := meta.tag_find(field, Field).or(.{});
        const RULES := validate.rules_of(field);
        const LABEL := label_of(field.name, &FIELD);
        if not FIELD.is_hidden {
            // By the field's name, so two fields may share a label and one that is renamed on screen stays the same.
            interface.identity_set(ui.id_named(around, field.name));
            let label := LABEL;
            let is_row_masked := is_masked or is_masked_field(field);
            // In place, so nothing is copied out and back, and a value that nobody changed is not written.
            let held := meta.field_pointer(value, field);
            if is_group(field.type) {
                if depth + 1 < DEPTH_MAX {
                    interface.label(present.label_shown(label), interface.look().style.text_dim);
                    has_changed = interface.fields(held, is_attempted, is_row_masked, depth + 1) or has_changed;
                } else {
                    interface.field_error(f"{label} is not shown: it lies more than {DEPTH_MAX} structs deep");
                }
            } else {
                let row: Row = .{ label, field = &FIELD, rules = &RULES, is_masked = is_row_masked };
                has_changed = interface.field_place(held, &row) or has_changed;
                let help := if FIELD.help != "" { FIELD.help } else { field.documentation };
                if help != "" {
                    interface.hover_card("help", fn[help](interface) interface.label(help));
                }
                // One that still waits to be filled in is no mistake yet.
                let is_checked := not is_row_masked or is_typed(field.type);
                if is_checked and (is_attempted or not is_blank(held)) and let .some(message) := validate.problem(
                    held,
                    RULES,
                    row.is_masked,
                ) {
                    interface.field_error(message);
                }
            }
        }
    }
    interface.identity_set(around);
    return has_changed;
};

const Row := struct {
    label: String;
    field: *Field;
    rules: *validate.Field;
    is_masked: b8;
};

const Interface.field_place := fn(interface: *mut Interface($State, $presenter), value: *mut $T, row: *Row) -> b8 {
    if row.is_masked and not is_typed(T) {
        // A choice cannot stand as stars.
        if interface.state.is_first_report(ui.id_named(interface.identity(), row.label)) {
            log.warn("a secret cannot be filled in here, and the form does not check it", .{ field = row.label });
        }
        interface.label(f"{present.label_shown(row.label)}: {MASKED}", interface.look().style.text_dim);
        return false;
    }
    // What stands there now is not told, only that something does.
    let kept := if is_blank(value) { row.field.placeholder } else { MASKED };
    if T == b8 {
        return interface.checkbox(row.label, value);
    } else if is_number(T) {
        if row.is_masked {
            return interface.secret_input(row.label, value, kept, fn(words) number_parse(T, words));
        }
        return interface.number_row(value, row);
    } else if meta.kind(T) is .enum {
        return interface.dropdown(row.label, value);
    } else if is_text(T) {
        return interface.text_row(value, row);
    } else if T == Color {
        return interface.color_picker(row.label, value);
    } else if T == time.Date {
        if row.is_masked {
            return interface.secret_input(row.label, value, kept, fn(words) time.Date.parse(words).value());
        }
        return interface.date_picker(row.label, value);
    } else if T == math.Quaternion {
        let mut angles := value.to_euler();
        // Written only when it changed: there and back is not always the same quaternion.
        if not interface.angles_row(&mut angles, row.label) {
            return false;
        }
        *value = math.Quaternion.from_euler(angles).normalize();
        return true;
    } else if T == f32x3 and row.field.look == .angles {
        let mut angles: transform.Euler = .{ pitch = value.x, yaw = value.y, roll = value.z };
        if not interface.angles_row(&mut angles, row.label) {
            return false;
        }
        *value = .{ angles.pitch, angles.yaw, angles.roll };
        return true;
    } else if T == f32x2 or T == f32x3 or T == f32x4 {
        return interface.lanes_row(value, row);
    } else {
        interface.field_error(f"{row.label} is not shown: a form has no field for {T}");
        return false;
    }
};

/// What a number field of a `T` may hold.
const number_options := fn(T: type, row: *Row) -> entry.NumberInput {
    let rules := row.rules;
    let is_whole := meta.kind(T) is .integer;
    let mut least := rules.minimum.map(validate.Bound.to_f64).or(-f64.infinity);
    let mut most := rules.maximum.map(validate.Bound.to_f64).or(f64.infinity);
    if is_whole {
        least = math.max(least, math.max(convert.round_nearest(f64, T.minimum), -WHOLE_MAX));
        most = math.min(most, math.min(convert.round_nearest(f64, T.maximum), WHOLE_MAX));
        // The next whole number, where the bound itself is not allowed.
        if let .some(above) := rules.above {
            least = math.max(least, math.floor(above.to_f64()) + 1.0);
        }
        if let .some(below) := rules.below {
            most = math.min(most, math.ceil(below.to_f64()) - 1.0);
        }
    }
    let is_ranged := (rules.minimum is .some(_)) and (rules.maximum is .some(_)) and least < most;
    let fitting := if is_ranged and not is_whole { (most - least) / RANGE_STEPS } else { 1.0 };
    return .{
        minimum = least,
        // Rules that leave nothing are broken by every number, which the message under the field says.
        maximum = math.max(least, most),
        step = if row.field.step > 0.0 { row.field.step } else { fitting },
        decimals = if is_whole { 0 } else { row.field.decimals },
        is_ranged,
        unit = row.field.unit,
    };
};

const number_parse := fn(T: type, words: String) -> ?T {
    let number := T.parse(words).value()?;
    if meta.kind(T) is .float and not math.is_finite(number) {
        return .none;
    }
    return .some(number);
};

const Interface.number_row := fn(interface: *mut Interface($State, $presenter), value: *mut $T, row: *Row) -> b8 {
    let options := number_options(T, row);
    if row.field.look != .slider or not options.is_ranged {
        return interface.number_input(row.label, value, options);
    }
    let mut shown := convert.round_nearest(f32, *value);
    let slider: ui.Slider = .{
        minimum = convert.round_nearest(f32, options.minimum),
        maximum = convert.round_nearest(f32, options.maximum),
        step = convert.round_nearest(f32, options.step),
        is_shown = true,
        decimals = options.decimals,
        unit = if options.unit != "" { f" {options.unit}" } else { "" },
    };
    if not interface.slider(row.label, &mut shown, slider) {
        return false;
    }
    *value = convert.saturate(T, shown);
    return true;
};

const Interface.text_row := fn(interface: *mut Interface($State, $presenter), value: *mut $T, row: *Row) -> b8 {
    // Four bytes to a character at most, so a full field may still be too long, which the message under it says.
    let length_max := row.rules.length_max.or(math.max(row.rules.length_min.or(0) * 2, LENGTH_MAX));
    let bytes_max := math.min(length_max, edit.UNDO_BYTES_MAX / 4) * 4;
    let options: ui.TextInput = .{ placeholder = row.field.placeholder, is_masked = row.is_masked, bytes_max };
    return interface.text_input(row.label, value, options);
};

const Interface.angles_row := fn(
    interface: *mut Interface($State, $presenter),
    angles: *mut transform.Euler,
    label: String,
) -> b8 {
    interface.label(present.label_shown(label), interface.look().style.text_dim);
    let options: entry.NumberInput = .{
        minimum = -ANGLE_LIMIT,
        maximum = ANGLE_LIMIT,
        step = ANGLE_STEP,
        decimals = 1,
        unit = "°",
    };
    // Each on its own, or a turn of the first would leave the others out.
    let is_yawed := interface.angle_input(ANGLES[0], &mut angles.yaw, &options);
    let is_pitched := interface.angle_input(ANGLES[1], &mut angles.pitch, &options);
    let is_rolled := interface.angle_input(ANGLES[2], &mut angles.roll, &options);
    return is_yawed or is_pitched or is_rolled;
};

/// Radians, shown in degrees.
const Interface.angle_input := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    angle: *mut f32,
    options: *entry.NumberInput,
) -> b8 {
    let mut turned := math.degrees(*angle);
    if not interface.number_input(label, &mut turned, *options) {
        return false;
    }
    *angle = math.radians(turned);
    return true;
};

const Interface.lanes_row := fn(interface: *mut Interface($State, $presenter), value: *mut $T, row: *Row) -> b8 {
    interface.label(present.label_shown(row.label), interface.look().style.text_dim);
    if not interface.panel_begin("lanes", .{ direction = .grid, columns = T.count, is_frameless = true }) {
        return false;
    }
    let options := number_options(f32, row);
    let mut has_changed: b8 = false;
    for lane in 0 .. T.count {
        let mut number := value[lane];
        if interface.number_input(LANES[lane], &mut number, options) {
            value[lane] = number;
            has_changed = true;
        }
    }
    interface.panel_end();
    return has_changed;
};

/// Nobody has filled it in yet.
const is_blank := fn(value: *$T) -> b8 {
    if is_text(T) {
        return value.view() == "";
    } else if is_number(T) {
        return convert.round_nearest(f64, *value) == 0.0;
    } else {
        return false;
    }
};
