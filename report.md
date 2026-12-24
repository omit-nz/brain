# Work graph task 5, part 1: registration and post ids

Code branch: `work-graph-t5-reg`, from `origin/work-graph-1a` at `7c7ec83`.

Steps:

1. Vault test `a_writer_start_has_every_namespace` gains `"work"`, red; then register `BRAIN_WORK_MIGRATIONS` in `daemon.rs` `writer_index` and `usage.rs` `make`; green; push.
2. `room_read_and_new_print_each_post_id` and the golden bytes gain the id, red; then `post_lines` prints it; docs; green; push.
3. The whole workspace as an ordinary user, clippy with `-D warnings`, fmt.

Status: started, nothing built yet.
