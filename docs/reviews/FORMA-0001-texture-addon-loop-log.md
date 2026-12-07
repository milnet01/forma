# FORMA-0001 texture add-on — loop log

## Cold-eyes loop log

| Loop | Date | Reviewer | Q1 | Q2 | Q3 | Q4 | Outcome |
|---|---|---|---|---|---|---|---|
| 1 | 2026-12-07 | review-contract, 2 lanes (neutral-lane, every lane held every question) | 1 | 2 | 5 | 1 | 9 verified, 9 fixed (7 from lanes, both lanes found 5 of them; 2 from settling a lane's open question). Main fixes: untextured parts carry no glTF material; decal frame and lift unit; box u/v orientation; cylinder u as angle × radius with a tolerance; script `load()` reads under `--root`; INV-5/INV-9 exempt from the plain-GLB stub; INV-5 compares world-space part bounds. 4 dismissed (not material or local detail), 1 open question resolved clean. Packet build (1b) found no citation defect. Deletion carve-out: "flat" removed from §2.4. |
| 2 | 2026-12-07 | review-contract, 2 lanes (neutral-lane, every lane held every question) | 3 | 1 | 1 | 3 | 8 verified, 8 fixed; these final fixes were read by no lane. Cap reached (2 loops for a spec): calm cap, 3 of 8 findings landed on loop-1 text (§4.2 last-modified part, §7 stub exceptions, INV-6 set file). Second share not informative: the spec is new, so every finding is inside the armed span. Main fixes: patch merges into core's material objects and sets emissiveFactor; relative image paths; non-scene export by recorded part name; INV-1 checks Cargo.lock; INV-9 renders; INV-11 exempt from the stub; memory bound stated per image. 1 open question left for the build: instances sharing a re-UV'd prototype under `--scene`. Status set to accepted. |
