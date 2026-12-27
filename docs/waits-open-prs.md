# What the wait check finds in the open pull requests

Of 69 open pull requests, 38 hold waits the check would call new, and 31 hold none. Main alone holds none that its list does not have.

Measured on 2026-12-27 on main `ac3abe6e6f`, with the check from `bc7115d0b8` (branch `ci/no-arbitrary-waits-check`). `waits.toml` was read as it is there and not changed.

## Main alone

- The check finds **402 waits in 72 files**: 366 Rust, 28 Python, 5 Swift, 2 shell and workflow, 1 PowerShell.
- Its list has 402. **None is new since `f3d972b257`**, and no listed wait is gone. The 13 commits on main since then change 38 files and add no wait.

## How a wait is counted as new

- Each head was merged with main in a scratch clone, the check was added, and its own scan was run. The scan code was not changed.
- A wait is new by the check's own rule: a function holds more waits than the same function in the same file has on main. A wait swapped for another in one function is not new. A function that is renamed, or moved to another file, is.
- 21 heads merge cleanly. **48 do not** ("no" in the table). Those were scanned as they are, unmerged, against the commit where they left main. A wait main has since gained in the same function is not counted.
- Many pull requests stand on another one. Their number includes the waits of the ones below them. "Own" is the part that is new against the pull request's own base branch; a dash means the base is main.
- So the numbers add up to 478, but only 267 are different waits.

## Pull requests with new waits

| Pull request | Head | New waits | Own | Merges with main | Files |
|---|---|---|---|---|---|
| #472 | `49c18f8ea3` | 61 | - | yes | `crates/brain/tests/it/open.rs` 18, `crates/brain/tests/it/web.rs` 18, `crates/brain/tests/it/daemon.rs` 9, `crates/brain/src/daemon.rs` 8, `crates/brain-platform/tests/it/ipc.rs` 4, `crates/brain-platform/tests/it/web.rs` 2, `crates/brain-platform/tests/it/browser.rs` 1, `scripts/web-views.test.mjs` 1 |
| #430 | `15b36b22cb` | 41 | 7 | no | `crates/brain/tests/it/remote.rs` 35, `crates/brain/src/remote.rs` 3, `crates/brain/src/mcp.rs` 2, `crates/brain-platform/tests/it/stop.rs` 1 |
| #426 | `5bbc2bc906` | 36 | 9 | yes | `crates/brain/tests/it/remote.rs` 32, `crates/brain/src/remote.rs` 3, `crates/brain-platform/tests/it/stop.rs` 1 |
| #429 | `0cedc33acd` | 35 | 0 | no | `crates/brain/tests/it/remote.rs` 31, `crates/brain/src/remote.rs` 3, `crates/brain-platform/tests/it/stop.rs` 1 |
| #427 | `66196366e9` | 35 | 1 | no | `crates/brain/tests/it/remote.rs` 31, `crates/brain/src/remote.rs` 3, `crates/brain-platform/tests/it/stop.rs` 1 |
| #409 | `7b34547873` | 35 | - | no | `crates/brain-sync/tests/it/threads.rs` 13, `crates/brain/tests/it/sync.rs` 9, `crates/brain/tests/it/sync_join.rs` 7, `crates/brain-sync/tests/it/waiter.rs` 2, `crates/brain-sync/src/testing.rs` 1, `crates/brain/src/sync_http.rs` 1, `crates/brain/tests/it/daemon.rs` 1, `crates/brain/tests/it/sync_log.rs` 1 |
| #412 | `76db0658e2` | 28 | - | no | `crates/brain/tests/it/parent_gone.rs` 23, `crates/brain-platform/src/process.rs` 3, `crates/brain/tests/it/mcp.rs` 2 |
| #424 | `b54848566d` | 27 | - | yes | `crates/brain/tests/it/remote.rs` 24, `crates/brain/src/remote.rs` 3 |
| #353 | `5897c82ed9` | 27 | 2 | no | `crates/brain-sync/tests/it/threads.rs` 13, `crates/brain/tests/it/sync_join.rs` 7, `crates/brain-sync/tests/it/waiter.rs` 2, `crates/brain/tests/it/sync.rs` 2, `crates/brain-sync/src/testing.rs` 1, `crates/brain/src/sync_http.rs` 1, `crates/brain/tests/it/sync_log.rs` 1 |
| #439 | `606cb44176` | 17 | 0 | no | `crates/brain-platform/src/secret/deadline.rs` 16, `crates/brain-platform/tests/it/secret_linux.rs` 1 |
| #367 | `35b8d32c3d` | 17 | - | no | `crates/brain-platform/src/secret/deadline.rs` 16, `crates/brain-platform/tests/it/secret_linux.rs` 1 |
| #257 | `19561e0a3d` | 16 | 10 | no | `crates/brain-index/tests/it/upgrade.rs` 7, `crates/brain-index/tests/it/sessions.rs` 3, `crates/brain/tests/it/daemon.rs` 3, `crates/brain-index/src/db.rs` 1, `crates/brain-sync/tests/it/state.rs` 1, `scripts/upgrade-check.test.sh` 1 |
| #285 | `1d102e77eb` | 13 | - | no | `crates/brain-tray/tests/it/main.rs` 6, `crates/brain-tray/tests/it/installed.rs` 3, `crates/brain-tray/tests/it/clicks.rs` 2, `crates/brain-platform/tests/it/gui.rs` 1, `crates/brain-tray/tests/it/binary.rs` 1 |
| #290 | `4ca4bd987e` | 12 | 1 | no | `crates/brain-tray/tests/it/main.rs` 6, `crates/brain-tray/tests/it/installed.rs` 3, `crates/brain-platform/tests/it/gui.rs` 1, `crates/brain-tray/tests/it/binary.rs` 1, `crates/brain-tray/tests/it/shortcut.rs` 1 |
| #379 | `6d57f2da27` | 11 | 9 | no | `crates/brain/tests/it/listen.rs` 4, `crates/brain/tests/it/room_watch.rs` 2, `crates/brain-index/tests/it/floor_view.rs` 1, `crates/brain/tests/it/daemon.rs` 1, `crates/brain/tests/it/floor_closed.rs` 1, `crates/brain/tests/it/floor_doors.rs` 1, `crates/brain/tests/it/follow/clearing.rs` 1 |
| #482 | `451d974af2` | 6 | 0 | no | `crates/brain/tests/it/daemon.rs` 2, `crates/brain/tests/it/main.rs` 2, `crates/brain/src/room_watch.rs` 1, `scripts/postinstall.test.sh` 1 |
| #440 | `205198f09b` | 6 | 4 | no | `crates/brain/tests/it/daemon.rs` 2, `crates/brain/tests/it/main.rs` 2, `crates/brain/src/room_watch.rs` 1, `scripts/postinstall.test.sh` 1 |
| #256 | `9f156c6ae9` | 6 | 3 | no | `crates/brain/tests/it/daemon.rs` 3, `crates/brain-index/tests/it/upgrade.rs` 2, `crates/brain-index/src/db.rs` 1 |
| #393 | `8dad485a26` | 5 | - | no | `crates/brain/tests/it/chatgpt.rs` 5 |
| #461 | `efd6bae7a6` | 4 | - | no | `crates/brain-platform/src/process.rs` 3, `crates/brain/tests/it/work_cmd.rs` 1 |
| #460 | `14d00a22db` | 4 | 0 | no | `crates/brain/tests/it/daemon.rs` 2, `crates/brain/src/room_watch.rs` 1, `scripts/postinstall.test.sh` 1 |
| #421 | `2793458e06` | 4 | 3 | no | `crates/brain-screen/tests/it/forget.rs` 2, `crates/brain-screen/src/store/forget.rs` 1, `crates/brain-screen/tests/it/store.rs` 1 |
| #384 | `38509eed3a` | 4 | - | no | `crates/brain-platform/tests/it/screen_x11.rs` 3, `crates/brain-platform/src/screen/linux/x11.rs` 1 |
| #454 | `10ef393919` | 3 | 0 | no | `crates/brain/tests/it/names.rs` 2, `crates/brain-hours/tests/it/store.rs` 1 |
| #453 | `feb9a54b1a` | 3 | 2 | no | `crates/brain/tests/it/names.rs` 2, `crates/brain-hours/tests/it/store.rs` 1 |
| #391 | `a73cc336a6` | 3 | - | no | `crates/brain/tests/it/fence_loss.rs` 2, `crates/brain/tests/it/share.rs` 1 |
| #250 | `0b9dc46a7d` | 3 | 3 | no | `crates/brain-index/tests/it/upgrade.rs` 2, `crates/brain-index/src/db.rs` 1 |
| #423 | `7a0c80317e` | 2 | - | no | `crates/brain-platform/src/clipboard.rs` 2 |
| #392 | `36524157be` | 2 | - | no | `crates/brain/tests/it/setup.rs` 2 |
| #368 | `91b0d039f8` | 2 | - | yes | `crates/brain-index/src/db.rs` 1, `crates/brain-index/tests/it/edges.rs` 1 |
| #255 | `3c74f6a2d6` | 2 | 2 | no | `crates/brain/tests/it/floor_closed.rs` 1, `crates/brain/tests/it/floor_doors.rs` 1 |
| #222 | `4a2189f0cd` | 2 | - | no | `crates/brain-index/src/gpu.rs` 2 |
| #478 | `1bb9d57aa5` | 1 | - | yes | `crates/brain/tests/it/setup_window.rs` 1 |
| #451 | `d2ce46bedb` | 1 | 1 | no | `crates/brain-hours/tests/it/store.rs` 1 |
| #436 | `e693be79f5` | 1 | - | no | `crates/brain/tests/it/daemon.rs` 1 |
| #418 | `b46cf11a6a` | 1 | 1 | no | `crates/brain-screen/tests/it/store.rs` 1 |
| #278 | `4a60b5b8b3` | 1 | 1 | no | `crates/brain/tests/it/desktop.rs` 1 |
| #246 | `10467fd747` | 1 | - | no | `crates/brain/tests/it/floor_doors.rs` 1 |

## Pull requests with none

- Merged with main: #483, #481, #468, #467, #448, #413, #397, #390, #370, #348, #345, #289, #283, #280, #275, #251.
- Scanned unmerged: #456, #450, #422, #417, #408, #381, #364, #350, #342, #318, #292, #282, #281, #274, #248.

## Numbers to read with care

- **#472:** 7 of its 61 are calls in `open.rs` that hand `Duration::ZERO` to a helper, so they wait no time.
- **#409 and #353:** 8 waits in each are calls of `await_wait(n)` in `brain-sync`. The `n` is which wait to look for, not a time. The one real limit is inside the helper and is counted by itself.
- **#482, #440 and #460:** 1 wait in each, `scripts/postinstall.test.sh`, is a loop in a list of sample shell lines. The test writes it to a file and does not wait on it.
- **#482, #440 and #460:** these are opened against other branches, not main. Against the commit where they left main they have 24, 24 and 21 new waits, but all except 6, 6 and 4 are in main too, and in its list.
- **No listed wait goes stale** in the 21 heads that merge: none of them takes out a wait the list still has, which the check would also refuse.
- **#222:** both its waits were on main in `coreml.rs`. The test moved to `gpu.rs`. The check lets a list entry move with its function, so this needs an edit of the list and no new entry.

## What could not be scanned

- **No head failed to scan**, and no test file is in a language the check cannot read.
- **The merged state of 48 heads could not be scanned**, because they conflict with main: #482, #461, #460, #456, #454, #453, #451, #450, #440, #439, #436, #430, #429, #427, #423, #422, #421, #418, #417, #412, #409, #408, #393, #392, #391, #384, #381, #379, #367, #364, #353, #350, #342, #318, #292, #290, #285, #282, #281, #278, #274, #257, #256, #255, #250, #248, #246, #222. Their numbers can change once the conflicts are settled.
- **#468 and #390** merge with main, but conflict with files the check changes: `Cargo.lock` and `scripts/test.test.sh` in #468, `scripts/hooks.test.sh` in #390. They were scanned with only the check's new files added. The scan does not depend on the files that conflict.
- Only the scan for waits was run on the heads. Their other tests were not.

## Each new wait, by file and line

For a head that merges, the line is in the merged file. For one that does not, it is in the head.

### #472

- `crates/brain-platform/tests/it/browser.rs`: 72
- `crates/brain-platform/tests/it/ipc.rs`: 321, 362, 389, 494
- `crates/brain-platform/tests/it/web.rs`: 23, 28
- `crates/brain/src/daemon.rs`: 2323, 2328, 2346, 2371, 2389, 2403, 2423, 2458
- `crates/brain/tests/it/daemon.rs`: 2762, 2778, 2832, 2836, 2838, 2840, 2929, 3054, 3176
- `crates/brain/tests/it/open.rs`: 157, 329, 369, 387, 409, 500, 534, 571, 607, 623, 665, 706, 738, 753, 773, 790, 851, 895
- `crates/brain/tests/it/web.rs`: 59, 124, 166, 455, 477, 495, 524, 552, 613, 691, 730, 758, 774, 787, 812, 1251, 1278, 1325
- `scripts/web-views.test.mjs`: 8

### #430

- `crates/brain-platform/tests/it/stop.rs`: 13
- `crates/brain/src/mcp.rs`: 2866, 2872
- `crates/brain/src/remote.rs`: 1048, 1053, 1072
- `crates/brain/tests/it/remote.rs`: 79, 123, 153, 178, 366, 524, 537, 576, 601, 606, 620, 625, 630, 652, 658, 670, 741, 796, 837, 864, 866, 1028, 1219 (x2), 1261, 1882, 2617, 2690, 2703, 2765, 2772, 2784, 4059, 4150, 4168

### #426

- `crates/brain-platform/tests/it/stop.rs`: 13
- `crates/brain/src/remote.rs`: 755, 760, 779
- `crates/brain/tests/it/remote.rs`: 59, 79, 114, 142, 272, 285, 310, 340, 365, 370, 384, 389, 394, 416, 422, 434, 463, 514, 569, 610, 637, 639, 806, 997 (x2), 1039, 1181, 1254, 1267, 1329, 1336, 1348

### #429

- `crates/brain-platform/tests/it/stop.rs`: 13
- `crates/brain/src/remote.rs`: 914, 919, 938
- `crates/brain/tests/it/remote.rs`: 64, 108, 138, 163, 261, 419, 432, 471, 496, 501, 515, 520, 525, 547, 553, 565, 636, 691, 732, 759, 761, 923, 1114 (x2), 1156, 1957, 2030, 2043, 2105, 2112, 2124

### #427

- `crates/brain-platform/tests/it/stop.rs`: 13
- `crates/brain/src/remote.rs`: 908, 913, 932
- `crates/brain/tests/it/remote.rs`: 64, 84, 114, 139, 237, 395, 408, 447, 472, 477, 491, 496, 501, 523, 529, 541, 612, 667, 708, 735, 737, 899, 1090 (x2), 1132, 1790, 1863, 1876, 1938, 1945, 1957

### #409

- `crates/brain-sync/src/testing.rs`: 136
- `crates/brain-sync/tests/it/threads.rs`: 132, 140, 160, 169, 209, 221, 225, 261, 331, 337, 344, 382, 389
- `crates/brain-sync/tests/it/waiter.rs`: 31, 33
- `crates/brain/src/sync_http.rs`: 512
- `crates/brain/tests/it/daemon.rs`: 1122
- `crates/brain/tests/it/sync.rs`: 368, 395, 505, 529, 665, 716, 731, 829, 844
- `crates/brain/tests/it/sync_join.rs`: 66, 76, 82, 509, 658, 761, 796
- `crates/brain/tests/it/sync_log.rs`: 92

### #412

- `crates/brain-platform/src/process.rs`: 361, 528, 531
- `crates/brain/tests/it/mcp.rs`: 3420, 3429
- `crates/brain/tests/it/parent_gone.rs`: 152, 160, 193, 198, 306, 379, 403, 448, 494, 564, 618, 642, 712, 731, 805, 813, 817, 955, 964, 1103, 1144, 1165, 1171

### #424

- `crates/brain/src/remote.rs`: 451, 456, 475
- `crates/brain/tests/it/remote.rs`: 57, 77, 112, 134, 264, 277, 302, 332, 357, 362, 376, 381, 386, 408, 414, 426, 455, 506, 555, 628, 641, 703, 710, 722

### #353

- `crates/brain-sync/src/testing.rs`: 136
- `crates/brain-sync/tests/it/threads.rs`: 132, 140, 160, 169, 209, 221, 225, 261, 331, 337, 344, 382, 389
- `crates/brain-sync/tests/it/waiter.rs`: 31, 33
- `crates/brain/src/sync_http.rs`: 512
- `crates/brain/tests/it/sync.rs`: 433, 457
- `crates/brain/tests/it/sync_join.rs`: 66, 76, 82, 509, 658, 761, 796
- `crates/brain/tests/it/sync_log.rs`: 92

### #439

- `crates/brain-platform/src/secret/deadline.rs`: 38, 64, 66, 74, 88, 89, 97, 106, 108, 124, 140, 150, 168, 169, 173, 175
- `crates/brain-platform/tests/it/secret_linux.rs`: 50

### #367

- `crates/brain-platform/src/secret/deadline.rs`: 38, 64, 66, 74, 88, 89, 97, 106, 108, 124, 140, 150, 168, 169, 173, 175
- `crates/brain-platform/tests/it/secret_linux.rs`: 50

### #257

- `crates/brain-index/src/db.rs`: 1017
- `crates/brain-index/tests/it/sessions.rs`: 2527, 2535, 2564
- `crates/brain-index/tests/it/upgrade.rs`: 3071, 3871, 4128, 4183, 4187, 4196, 4272
- `crates/brain-sync/tests/it/state.rs`: 360
- `crates/brain/tests/it/daemon.rs`: 1434, 1658, 1695
- `scripts/upgrade-check.test.sh`: 502

### #285

- `crates/brain-platform/tests/it/gui.rs`: 37
- `crates/brain-tray/tests/it/binary.rs`: 28
- `crates/brain-tray/tests/it/clicks.rs`: 19, 27
- `crates/brain-tray/tests/it/installed.rs`: 49, 60, 77
- `crates/brain-tray/tests/it/main.rs`: 68, 309, 420, 424, 433, 441

### #290

- `crates/brain-platform/tests/it/gui.rs`: 37
- `crates/brain-tray/tests/it/binary.rs`: 28
- `crates/brain-tray/tests/it/installed.rs`: 49, 60, 77
- `crates/brain-tray/tests/it/main.rs`: 79, 301, 412, 421, 430, 438
- `crates/brain-tray/tests/it/shortcut.rs`: 48

### #379

- `crates/brain-index/tests/it/floor_view.rs`: 968
- `crates/brain/tests/it/daemon.rs`: 503
- `crates/brain/tests/it/floor_closed.rs`: 2613
- `crates/brain/tests/it/floor_doors.rs`: 868
- `crates/brain/tests/it/follow/clearing.rs`: 156
- `crates/brain/tests/it/listen.rs`: 158, 164, 929, 933
- `crates/brain/tests/it/room_watch.rs`: 825, 940

### #482

- `crates/brain/src/room_watch.rs`: 551
- `crates/brain/tests/it/daemon.rs`: 355, 358
- `crates/brain/tests/it/main.rs`: 935, 937
- `scripts/postinstall.test.sh`: 160

### #440

- `crates/brain/src/room_watch.rs`: 551
- `crates/brain/tests/it/daemon.rs`: 355, 358
- `crates/brain/tests/it/main.rs`: 935, 937
- `scripts/postinstall.test.sh`: 160

### #256

- `crates/brain-index/src/db.rs`: 929
- `crates/brain-index/tests/it/upgrade.rs`: 3076, 3381
- `crates/brain/tests/it/daemon.rs`: 1434, 1658, 1695

### #393

- `crates/brain/tests/it/chatgpt.rs`: 387, 410, 412, 744, 889

### #461

- `crates/brain-platform/src/process.rs`: 302, 313, 320
- `crates/brain/tests/it/work_cmd.rs`: 906

### #460

- `crates/brain/src/room_watch.rs`: 525
- `crates/brain/tests/it/daemon.rs`: 355, 358
- `scripts/postinstall.test.sh`: 160

### #421

- `crates/brain-screen/src/store/forget.rs`: 286
- `crates/brain-screen/tests/it/forget.rs`: 244, 566
- `crates/brain-screen/tests/it/store.rs`: 166

### #384

- `crates/brain-platform/src/screen/linux/x11.rs`: 343
- `crates/brain-platform/tests/it/screen_x11.rs`: 339, 484, 522

### #454

- `crates/brain-hours/tests/it/store.rs`: 381
- `crates/brain/tests/it/names.rs`: 866, 875

### #453

- `crates/brain-hours/tests/it/store.rs`: 362
- `crates/brain/tests/it/names.rs`: 866, 875

### #391

- `crates/brain/tests/it/fence_loss.rs`: 96, 214
- `crates/brain/tests/it/share.rs`: 339

### #250

- `crates/brain-index/src/db.rs`: 929
- `crates/brain-index/tests/it/upgrade.rs`: 3076, 3381

### #423

- `crates/brain-platform/src/clipboard.rs`: 227, 241

### #392

- `crates/brain/tests/it/setup.rs`: 1593, 1700

### #368

- `crates/brain-index/src/db.rs`: 947
- `crates/brain-index/tests/it/edges.rs`: 156

### #255

- `crates/brain/tests/it/floor_closed.rs`: 2366
- `crates/brain/tests/it/floor_doors.rs`: 862

### #222

- `crates/brain-index/src/gpu.rs`: 559, 563

### #478

- `crates/brain/tests/it/setup_window.rs`: 646

### #451

- `crates/brain-hours/tests/it/store.rs`: 362

### #436

- `crates/brain/tests/it/daemon.rs`: 936

### #418

- `crates/brain-screen/tests/it/store.rs`: 166

### #278

- `crates/brain/tests/it/desktop.rs`: 65

### #246

- `crates/brain/tests/it/floor_doors.rs`: 768
