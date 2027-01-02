#[cfg(not(test))]
#[allow(unused_macros)]
macro_rules! println {
    () => {{
        let _ = ::std::io::Write::write_all(&mut ::std::io::stdout(), b"\n");
    }};
    ($($arg:tt)*) => {{
        let _ = ::std::io::Write::write_fmt(&mut ::std::io::stdout(), format_args!("{}\n", format_args!($($arg)*)));
    }};
}

#[cfg(not(test))]
#[allow(unused_macros)]
macro_rules! print {
    ($($arg:tt)*) => {{
        let _ = ::std::io::Write::write_fmt(&mut ::std::io::stdout(), format_args!($($arg)*));
    }};
}

#[cfg(not(test))]
#[allow(unused_macros)]
macro_rules! eprintln {
    () => {{
        let _ = ::std::io::Write::write_all(&mut ::std::io::stderr(), b"\n");
    }};
    ($($arg:tt)*) => {{
        let _ = ::std::io::Write::write_fmt(&mut ::std::io::stderr(), format_args!("{}\n", format_args!($($arg)*)));
    }};
}

#[cfg(not(test))]
#[allow(unused_macros)]
macro_rules! eprint {
    ($($arg:tt)*) => {{
        let _ = ::std::io::Write::write_fmt(&mut ::std::io::stderr(), format_args!($($arg)*));
    }};
}

pub mod b64;
pub mod bridge;
pub mod compact;
pub mod examples;
pub mod install;
pub mod protocol;
pub mod registry;
pub mod server;
pub mod tools;

mod process;

pub const SERVER_NAME: &str = "hammer-pro";
pub const PRODUCT_NAME: &str = "Hammer Pro";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BRIDGE_ARG: &str = "--mcp";
pub const INSTANCE_ENV: &str = "HAMMERPRO_INSTANCE";
pub const DIR_ENV: &str = "HAMMERPRO_MCP_DIR";
/// Set to `full` to list every tool with its schema, for a client without `find_tools` in mind.
pub const TOOLS_ENV: &str = "HAMMERPRO_MCP_TOOLS";
pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

pub const NO_INSTANCE_TEXT: &str = "No Hammer Pro window has its MCP server switched on. Open Hammer Pro, tick MCP > \
     MCP server in the menu bar to switch it on (it is off by default), then try again. Call list_instances to see \
     the windows with MCP on.";

/// Put before `INSTRUCTIONS` when the bridge lists only the common tools.
pub const SHORT_INSTRUCTIONS: &str = "Only the common tools are listed. find_tools finds the others and gives their \
     arguments; run_read and run_edit call any of them, several in one go: put in one group every call that does not \
     need your judgement in between, and use fields to keep only what you need. ";

pub const INSTRUCTIONS: &str = "Hammer Pro is a Source engine (Garry's Mod) map editor. These tools edit the map \
     open in a Hammer Pro window: coordinates are Source units (Z up), every edit is one undo step labelled \
     \"MCP: <tool>\" that the user can undo. Object ids are the VMF ids; when an entity and a solid share an id, ids \
     names the entity: use solid_ids for the solid. \
     To build or dress a place, work like a mapper, in stages: 1. get_map_info, then mapping_guide (start, then the \
     topic of each stage: scale, materials, lighting...): it holds the sizes, light values and habits that make a \
     map look right. 2. Choose materials and models with your eyes: browse_assets. 3. build_layout makes sealed \
     rooms with doors, windows, frames and trims in one call (find_tools names gives its arguments); build_object \
     makes furniture, railings, machines and masts, create_surface clean materials, create_sign signs and screens, \
     build_mechanism sliding doors, lifts and trains that work, hang_lamps the lamps and light of a room, \
     add_ambience its sounds, create_brush the rest. 4. look_around shows the \
     result from several places at once: look after every stage and correct before you go on. 5. review_map tells \
     what is wrong or poor and where, check_playability where a player gets stuck and whether the places that \
     matter are reached; repair, look again, and finish only when they find nothing that matters. \
     Precision: never guess from bounding boxes or origins. get_object_shape and get_model_info give the real size, \
     place_object and drop_to_surface put the real mesh exactly on, against or next to things, check_placement and \
     find_floating_objects verify. A placement_note in an answer names an object that floats, sinks or overlaps: \
     fix it before going on. \
     Finish: every light has a visible lamp, small and decorative brushes are func_detail, optimize_map and \
     check_leaks find nothing left to do.";
