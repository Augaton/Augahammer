A modern site that is realistic and clean: laboratory, secure station, control room, clinic, technical building. Clean does not mean empty: the surfaces are calm, and everything that stands there has a use.

Make your own family first, five or six calls in one run_edit, always in the same subfolder (`create_surface`):
- walls: wall_panels in white 200 204 204, and the same panels in grey 92 98 104 for the lower band and the technical rooms
- structure and big halls: cast_concrete 142 142 138; columns, frames and stairs: smooth_concrete, a little darker
- floors: resin_floor 108 114 118 inside, tread_plate on footbridges and ramps
- ceiling: ceiling_tiles in rooms, concrete in halls
- one dark tone for frames, feet and edges: painted_metal 34 37 41
- one accent and only one, for railings, doors or a line along the walls: painted_metal 196 104 32 or 28 92 148. hazard_stripes only where something is dangerous: a dock edge, a lift, a heavy door.
Reflections need an env_cubemap in every room at 64 high, and cubemaps built with the compile or in the game.

Walls in three parts: a dark skirting of 6, a grey band up to 40, white panels above, and a thin dark or accent line between them, 1 deep. Put the joints of the panels on the corners and the doors: rooms in multiples of 64. Doors of 64x112 or 112x128 have a dark frame 8 wide that comes out by 4. Sliding doors (`build_mechanism`) suit such a place better than hinged ones. Windows between a control room and a hall: glass 2 thick, set back, mullions every 64 to 96.

Signs (`create_sign`): the name of the room at 120 high beside or above each door, large numbers on the walls of halls, arrows at each crossing, a warning at each danger, one big name on the facade with letters of 32 to 64. Same style everywhere: plain or dark for rooms, warning for danger, exit for the way out. Screens: style screen with four or five short lines, on a desk or a rack.

Furniture (`build_object`): desk with screens, cabinet as lockers or server racks, shelf, table, glass_case, railing at each drop (stairs bring their own: railing both in `create_stairs`), lattice for masts and girders, beam for frames. Made with your family of materials they match the rooms better than worn models. Add a few models that carry life: chairs, a coat rack, a plant, a handtruck. Leave out rust, rubbish and broken things, except in one place that tells a story.

Light: cold white 226 236 250 in laboratories and control rooms, warm 255 240 215 where people live and wait, and keep that rule in the whole map. White walls send much light back: level 0.6 in `hang_lamps`; by hand, under a ceiling at 192, a light_spot of 350 to 600 (cone 80, inner 42) with a light of a tenth of it, less than elsewhere. In a hall of 320, 1300. A red or blue line of light of 60 to 110 shows a door or a facade.

Sound (`add_ambience`): laboratory or office in the rooms, machines behind the heavy doors, hall in the big space, and a hum at the electric boxes.

Order of the visit: a small arrival hall, a check (glass, scanner, badge), one long view on the big room, then the rooms around it. Show the big thing early through a window, and reach it late.
