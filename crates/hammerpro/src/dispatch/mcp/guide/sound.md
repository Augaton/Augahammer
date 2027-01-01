A map without sound feels dead, even a beautiful one.

- env_soundscape: one per kind of place (street, corridor, machine room), in sight of the players, radius large enough to reach the doors. The last one heard goes on until another takes over, so every kind of place needs one. `list_soundscapes` gives the names the game has, `edit_soundscape` makes one for this map, `soundscape_at` tells which one plays at a point.
- ambient_generic for one source: a machine, a fan, a lamp that hums. Give it a looping sound (`search_sounds`), a radius of 512 to 1250, and leave "is not looped" off. Clear "play everywhere" unless it is music.
- Doors, buttons and lifts have sound keys: use them.
- The material gives the footsteps and the impact sound: metal grates, wood and tiles make a place more real than a soundscape.
- Echo: env_soundscape carries it for the room; big halls and tunnels need a soundscape with a matching dsp.
- Quiet places make loud ones strong. One clear sound per room is enough.
