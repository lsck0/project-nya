//! The form that refuses a program without an error: the first one that a later phase brings, by its place.
//!
//! 1. `instances_known` lists what the program declares, reaches and names, in the order it is read.
//! 2. `form_find` checks those that the phase stops once more, each recorded, and takes the first form of one's own.
//! 3. Where all of them checked, it is the first declaration whose code no shader or no host is lowered with yet.

use std::cell::Cell;

use harness::crash::NotSupported;

use super::{declared_form_span, instance_read, scopes_all, unlowered_place_find};
use crate::database::{
    Database, Declaration, Instance, file_of_index, is_outlined, outline_declaration, shader_diagnostics, supported,
};
use crate::diagnostic::{FileId, Span};
use crate::query::{Holder, Location, Seen, declaration_record};

/// Where a program holds the form that `phase` brings and that refuses it: the innermost type, value or statement whose
/// check it stopped, or what a declaration declares where it stands in none of these. Of the declarations that `phase`
/// stops it is the first, as the program is read, whose own form that is, since the others only name such a one; then
/// the first whose code is not lowered, for the host or for a shader. `None` where no declaration holds it.
pub fn form_find(database: &Database, phase: &'static str) -> Option<Location> {
    let instances = instances_known(database);
    let mut form_named = None;
    for &instance in &instances {
        if instance_phase(database, instance) != Some(phase) {
            continue;
        }
        let declaration = instance.declaration(database);
        let (recording, is_kept) =
            kept_form_watch(|| declaration_record(declaration, |seen| instance_read(database, instance, seen)));
        let span = if is_kept { recording.form } else { recording.form_waiting.or(recording.form) };
        let Some(location) = form_location(database, declaration, span) else { continue };
        if !is_kept || recording.form_waiting.is_some() {
            return Some(location);
        }
        form_named = form_named.or(Some(location));
    }
    if form_named.is_some() {
        return form_named;
    }
    // An entry takes no argument, and a constant that the compiler writes is none without its own.
    let mut entries = instances.iter().filter(|instance| instance.arguments(database).is_empty());
    let shader = entries.find_map(|instance| {
        let entry = instance.declaration(database);
        supported(|| shader_diagnostics(database, entry)).err().filter(|form| form.0 == phase)?;
        let (holder, span) = supported(|| unlowered_place_find(database, entry)).ok()??;
        form_location(database, holder, Some(span))
    });
    shader.or_else(|| {
        let waits = |instance: &&Instance| {
            supported(|| database.instance_code(**instance)).is_err_and(|NotSupported(found)| found == phase)
        };
        let instance = instances.iter().find(waits)?;
        form_location(database, instance.declaration(database), None)
    })
}

/// Where a form of a declaration's copy stands in its file, what the declaration declares without one.
fn form_location(database: &Database, declaration: Declaration, form: Option<Span>) -> Option<Location> {
    let span = form.or_else(|| declared_form_span(database, declaration))?;
    let start = database.declaration_start(declaration)?;
    Some(Holder { declaration, file: declaration.file(database), start }.location(span.start, span.end))
}

/// All that the files read whole declare, the instances it leads to, and what it names of the files read in outline,
/// whatever forms of a later phase the program holds.
fn instances_known(database: &Database) -> Vec<Instance> {
    let scopes = scopes_all(database);
    let whole = scopes.iter().filter(|&&file| !is_outlined(database, file));
    let declared = whole.flat_map(|&file| database.declarations(file));
    let mut instances: Vec<Instance> = declared.map(|declaration| Instance::of(database, declaration)).collect();
    instances.extend(database.instances_found().reached.iter().map(|&(_, instance)| instance));
    for &(id, key) in &database.names_held().keys {
        let file = file_of_index(database, id);
        let outline = database.file_outline(file);
        let named = outline.iter().flat_map(|outline| outline.named(key));
        instances.extend(named.map(|entry| Instance::of(database, outline_declaration(database, file, entry))));
    }
    instances
}

/// The phase that brings the first form which stops the check of an instance's signature or body, or which its body
/// waits for.
fn instance_phase(database: &Database, instance: Instance) -> Option<&'static str> {
    if let Err(phase) = database.declaration_signature_or_phase(instance.declaration(database)) {
        return Some(phase);
    }
    match database.instance_check_or_phase(instance) {
        Ok(body) => body.waits_for,
        Err(phase) => Some(phase),
    }
}

impl Seen<'_> {
    /// Makes the form at `span` the one being checked and returns the one around it, for `form_end`. A form that stops
    /// the check never ends, so the recording holds it.
    pub(crate) fn form_begin<Place>(self, span: Place) -> Option<Span>
    where
        Place: FnOnce() -> Span,
    {
        let mut recording = self.recording()?;
        let around = recording.form;
        // What a template of another file wrote has no place in the recorded copy.
        recording.form = Some(span()).filter(|span| span.file == FileId(0)).or(around);
        around
    }

    /// Makes `around` the form being checked again.
    pub(crate) fn form_end(self, around: Option<Span>) {
        if let Some(mut recording) = self.recording() {
            recording.form = around;
        }
    }

    /// The form being checked waits for a later phase, and the check goes on without its value.
    pub(crate) fn form_waits(self) {
        if let Some(mut recording) = self.recording() {
            recording.form_waiting = recording.form_waiting.or(recording.form);
        }
    }
}

thread_local! {
    /// Whether a query raised the phase of a form it kept on this thread since `kept_form_watch` last looked.
    static KEPT_FORM_RAISED: Cell<bool> = const { Cell::new(false) };
}

/// Notes that a query raises the phase of a form that stopped it before.
pub(crate) fn kept_form_raised() {
    KEPT_FORM_RAISED.set(true);
}

/// What `work` gives, and whether it asked a query that a form had stopped, which `work` then names and does not hold.
fn kept_form_watch<Answer, Work>(work: Work) -> (Answer, bool)
where
    Work: FnOnce() -> Answer,
{
    KEPT_FORM_RAISED.set(false);
    let answer = work();
    (answer, KEPT_FORM_RAISED.get())
}
