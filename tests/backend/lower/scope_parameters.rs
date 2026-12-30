//! A file whose scope line has parameters, R-229, R-238, natively: the values each import reads, one object and one set
//! of symbols for each set of arguments, and the code of an `if` over a parameter that is false.

use std::path::Path;

use harness::sim::Platform;

use super::{nya, project_executable_run, project_write};

const RING: &str = r#"scope ring(slots: u64 = 8, name: String = "ring", traced: b8 = false) requires slots > 0;

pub const Ring := struct {
    items: u8[slots] = .{};
};

pub const total: u64 = slots * 2;

pub const Ring.count := fn(self: *Ring) -> u64 {
    if traced {
        return ring_traced();
    }
    return self.items.count;
};

pub const named := fn() -> String {
    return name;
};

const ring_traced := fn() -> u64 {
    return total + 1;
};
"#;

const MAIN: &str = r#"scope main;

const io := scope "std/io";
const large := scope "ring"(.{ slots = 1024 });
const same := scope "ring"(.{ slots = 512 * 2 });
const plain := scope "ring";
const given := scope "ring"(.{ slots = 8 });
const other := scope "ring"(.{ slots = plain.total, name = "other", traced = true });

const main := fn() {
    let first := large.Ring.{};
    let second: same.Ring = first;
    let third: given.Ring = plain.Ring.{};
    let fourth := other.Ring.{};
    io.println(plain.named());
    io.println(other.named());
    if second.count() == 1024 and third.count() == 8 and fourth.count() == 33 and large.total == 2048 {
        io.println("each reads its own");
    }
};
"#;

/// The objects of the scope `ring` in the cache of a built project, sorted.
fn ring_objects(platform: &Platform, project: &str) -> Vec<(String, Vec<u8>)> {
    let cache = Path::new(project).join("out/cache");
    let mut objects: Vec<(String, Vec<u8>)> = Vec::new();
    for path in platform.files.read_dir(&cache).expect("the cache lists") {
        let name = path.file_name().expect("an entry has a name").to_string_lossy().into_owned();
        if name.starts_with("ring") && name.ends_with(".o") {
            objects.push((name, platform.files.read(&path).expect("an object reads")));
        }
    }
    objects.sort();
    objects
}

fn holds(object: &[u8], name: &str) -> bool {
    object.windows(name.len()).any(|window| window == name.as_bytes())
}

#[test]
fn each_set_of_arguments_is_one_object_with_its_own_values() {
    let platform = Platform::real();
    let mut built = Vec::new();
    for (name, threads) in [("scope_parameters_1", "1"), ("scope_parameters_4", "4")] {
        let project = project_write(&platform, name, &[("main.nl", MAIN), ("ring.nl", RING)]);
        let main = format!("{project}/main.nl");
        let (code, events) = nya(&["build", &main, "-compiler_threads", threads]);
        assert_eq!(code, 0, "it builds on {threads} threads: {events:?}");
        let run = project_executable_run(&platform, &project, "main");
        let printed = String::from_utf8_lossy(&run.stdout).into_owned();
        assert_eq!((run.code, printed.as_str()), (Some(0), "ring\nother\neach reads its own\n"));
        built.push(ring_objects(&platform, &project));
    }
    let objects = &built[0];
    let names: Vec<&str> = objects.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names.len(), 3, "the defaults, 1024 slots and the traced one: {names:?}");
    assert!(names.contains(&"ring.o"), "the defaults keep the file's name: {names:?}");
    let traced = objects.iter().filter(|(_, object)| holds(object, "ring_traced")).count();
    assert_eq!(traced, 1, "only the scope whose `traced` is true holds what its `if` calls");
    let other: Vec<&str> = built[1].iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, other, "the names do not depend on the threads");
}
