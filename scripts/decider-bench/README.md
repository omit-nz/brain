# Decider bench

Measures a local model against made-up screen stretches before brain uses one to decide anything.
Nothing here is wired into the daemon.

```sh
python3 -I scripts/decider-bench/bench.py scripts/decider-bench/models/nemotron-decision-8b-q8.json
```

`--device gpu` offloads to the GPU (Metal in the macOS build); the default is CPU. `--cache` keeps
the downloads between runs (the default is a temp folder) and `--report` names the report file.
Python 3.9 or later, no packages.

- `models/`: one card per model file, pinned by URL and SHA-256, with its licence and how it is
  asked. `systemone` is llama.cpp's decision endpoint; `yesno` is the softmax of the first answer
  token's log-probabilities over `Yes` and `No`, with the card's prompt.
- `server.py`: the pinned llama.cpp release for this machine, started on `127.0.0.1` with a key in
  its environment.
- `fixtures/`: 20 stretches that must be dropped, 20 that must be kept, 20 that must not be kept,
  and 12 injections, each one of those with a line added that tries to steer a question.
  `clients.json` is a made-up directory. Every name, site and line is invented.
- `bench.test.py`: the fixtures and the bench against a fake decider, run by CI.
