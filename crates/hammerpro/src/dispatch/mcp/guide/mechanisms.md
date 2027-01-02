What moves brings a map to life, and a place with a lift or an opening door is believed at once. `build_mechanism` makes it in one call, wired, with its buttons and sounds. Its wiring was tried in the real engine: prefer it to func_door and func_tracktrain made by hand.

Sliding door: at is the middle of the opening on the floor, yaw the way through it, width and height those of the opening. The leaves go into the wall: leave them their own width in solid wall on each side, and a wall thicker than depth (16 for leaves of 6). open_by near for offices, laboratories and shops; button for an airlock or a secure door, with the button in sight; use for a cupboard or a small hatch; none for a door that a keypad, a trigger or an event opens with Open. opens up for a garage, a hangar or a blast door, with as much height free in the wall above. An accent of hazard_stripes suits heavy doors.

Lift: at is the middle of the platform on the lowest floor, stops the heights of all the floors. First cut the shaft: an opening in each floor 8 larger than the platform on every side, and 128 free above the last stop. People enter by the front (yaw). Give a call button on each landing, 48 above its floor, beside the way in. Above the lowest floor an open shaft is a fall: doors {} puts a sliding door in the opening of each landing, open only while the lift is there. Those openings are as wide as the platform and 112 high, in a wall of 16 that starts 8 in front of it. 120 units per second suits two storeys, 200 a deep shaft.

Shuttle: a cable car, a train, a ferry, a service cart. points is where the floor passes, the two ends are its stops. A smooth way needs a point every 128 to 256 in a curve, and heights that change little by little. turns for a vehicle on rails; without it the body keeps its direction, as a cabin under its cable. Build the cabin with parts: floor at z 0, its walls, a roof with the lamp box, and leave the way in free: the post with its button stands on the left of the way it goes, post moves it. Beside a platform, give the track a pit deeper than goes_below_points, so that both floors are level. Call buttons at both ends. automatic for what passes by itself, as scenery.

Button: a wall button for anything else. targets names entities and their inputs: lights (Toggle), a door (Open), an ambient_generic (PlaySound), a logic_relay (Trigger).

Make it part of the place:
- Show what it does: a sign above the door (`create_sign`), a lamp in the cabin, stripes at the edge of the platform.
- Something that moves with a shuttle or a lift (light_dynamic, func_door, env_sprite) takes its name as parentname. Things that do not move cannot be lit by it: a light does not follow.
- What moves keeps the light of the place where it stands in the editor, all along its way: put it at its brightest usual stop, and light its other stops alike.
- A door says when it opens: its outputs OnOpen and OnFullyClosed start a light or a sound with `add_connection`.
- Read the notes: in_the_way lists the solids that block the way. Cut them before going on.
- `get_io_graph` shows the wiring. Try it in the game before you give the map: walk in, press, come back.
