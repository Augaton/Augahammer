A map without sound feels dead, even a beautiful one.

`add_ambience` does most of it, one call per room or per street: region is the box of the room, mood what it is (office, laboratory, machines, hall, tunnel, cave, street, forest...), sources the things that make a noise, at the place of the real object.
- Give every kind of place its own mood. The last soundscape heard goes on until another takes over: a corridor without one still sounds like the machine room behind you.
- It sets the places where the soundscape is heard, in sight of the players, and the answer tells how much of the room hears it. Below 0.9, call it again with a smaller region for the part that is left.
- Sources: neon on a tube that flickers, transformer on an electric box, fan on a vent, computer on a rack, drip under a broken pipe, fire, clock. One or two per room, never the same everywhere.
- Another sound: `search_sounds` gives its name, pass it as sound. Only a wave with a loop goes on for ever; the answer says when it has none.

By hand: `list_soundscapes` gives the names the game has, `edit_soundscape` makes one for this map, `soundscape_at` tells which one plays at a point.

What makes the rest:
- Doors, buttons and lifts have sound keys: use them. `build_mechanism` fills them.
- The material gives the footsteps and the impact sound: metal grates, wood and tiles make a place more real than a soundscape.
- Echo: a soundscape with dsp 1 lets the game measure the room by itself, and nearly all of them have it. Another value (`edit_soundscape`) only when a tunnel or a cavern must sound larger than it is.
- Quiet places make loud ones strong. One clear sound per room is enough.
