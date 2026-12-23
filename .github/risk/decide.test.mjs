import assert from 'node:assert/strict'
import * as Fs from 'node:fs'
import * as Test from 'node:test'
import { lane } from './decide.mjs'

const rules = JSON.parse(Fs.readFileSync(new URL('rules.json', import.meta.url)))

const file = (path, more = {}) => ({ path, status: 'modified', additions: 1, deletions: 0, ...more })
const laneOf = (f, r = rules) => lane([].concat(f), r).lane

Test.test('every list pattern, strong path and guard word has a path that goes red without it', () => {
  const rows = [
    ['needs-you', 0, '.github/workflows/ci.yml'],
    ['needs-you', 0, '.githooks/pre-commit'],
    ['needs-you', 0, 'lefthook.yml'],
    ['needs-you', 0, 'scripts/changed.sh'],
    ['needs-you', 0, 'crates/brain-repo-rules/src/lib.rs'],
    ...['install.sh', 'sign-mac.sh', 'release-key.sh', 'semver.sh', 'build-pkg.sh', 'verify-mcpb.sh', 'fetch-ort.sh'].map(
      s => ['needs-you', 0, `scripts/${s}`],
    ),
    ['needs-you', 0, 'pkg/scripts/postinstall'],
    ['needs-you', 0, 'mcpb/manifest.json'],
    ['needs-you', 0, 'crates/brain/src/update.rs'],
    ['needs-you', 0, 'crates/brain/src/keys/release.rs'],
    ['needs-you', 0, 'crates/brain-platform/src/codesign.rs'],
    ...['seal', 'wire', 'relay', 'sync'].map(c => ['needs-you', 0, `crates/brain-${c}/src/lib.rs`]),
    ...['sync', 'sync_actor', 'sync_http', 'sync_verify'].map(m => ['needs-you', 0, `crates/brain/src/${m}.rs`]),
    ...['secret', 'ipc'].map(m => ['needs-you', 0, `crates/brain-platform/src/${m}.rs`]),
    ...['disclosure', 'floor', 'no_ai', 'sharing', 'frontmatter'].map(m => [
      'needs-you',
      0,
      `crates/brain-note/src/${m}.rs`,
    ]),
    ...['caller_view', 'floors', 'sharing', 'scrub'].map(m => ['needs-you', 0, `crates/brain-index/src/${m}.rs`]),
    ['needs-you', 0, 'crates/brain-index/src/people/mod.rs'],
    ...['callers', 'fence', 'room_guard', 'share', 'floor_cmd'].map(m => ['needs-you', 0, `crates/brain/src/${m}.rs`]),
    ['needs-you', 0, 'crates/brain/src/import/blocklist.rs'],
    ...['index', 'hours', 'reflex'].map(c => ['needs-you', 0, `crates/brain-${c}/migrations/0001.sql`]),
    ...['store', 'callers', 'db'].map(m => ['needs-you', 0, `crates/brain-index/src/${m}.rs`]),
    ['needs-you', 0, 'crates/brain-index/src/db/keyed.rs'],
    ...['hours', 'reflex'].map(c => ['needs-you', 0, `crates/brain-${c}/src/store.rs`]),
    ['needs-you', 0, 'crates/brain-usage/migrations/0001_usage.sql'],
    ['needs-you', 0, 'crates/brain/src/usage.rs'],
    ...['report', 'usage'].map(c => ['needs-you', 0, `crates/brain-${c}/src/lib.rs`]),
    ['needs-you', 0, '.gitleaksignore'],
    ['needs-you', 0, '.config/nextest.toml'],
    ['needs-you', 0, '.gitattributes'],
    ['needs-you', 0, 'crates/brain/.gitattributes'],
    ['needs-you', 1, 'scripts/hooks.test.sh'],
    ...'shar no_ai people consent scrub frontmatter'.split(' ').map(w => ['needs-you', 1, `crates/x/tests/${w}.rs`]),
    ['stronger', 0, 'plugins/meet/Info.plist'],
    ['stronger', 0, 'crates/brain-serve/src/service.rs'],
    ...['daemon', 'mcp'].map(m => ['stronger', 0, `crates/brain/src/${m}.rs`]),
    ['needs-you', 0, 'crates/brain-index/src/upgrade.rs'],
    ['needs-you', 0, 'crates/brain-platform/src/fs.rs'],
    ...'guard floor fence privacy share secret disclos caller wall blocklist leak seal sync upgrade repo-rules'
      .split(' ')
      .map(w => ['needs-you', 1, `crates/x/tests/${w}.rs`]),
    ['stronger', 0, 'plugin/hooks/hooks.json'],
    ['stronger', 0, 'plugin/README.md'],
    ['stronger', 0, 'plugin-agy/a.json'],
    ...['connect', 'plugin', 'hook', 'codex_agents', 'setup'].map(m => ['stronger', 0, `crates/brain/src/${m}.rs`]),
    ...['service', 'process'].map(m => ['stronger', 0, `crates/brain-platform/src/${m}.rs`]),
    ['stronger', 0, 'crates/brain-index/build.rs'],
    ...['Cargo.toml', 'Cargo.lock', 'crates/brain/Cargo.toml', 'mcpb-like/package.json', 'x/package-lock.json'].map(p => [
      'stronger',
      0,
      p,
    ]),
    ['stronger', 0, 'plugins/meet/Package.swift'],
    ['stronger', 0, 'plugins/meet/Package.resolved'],
    ['alone', 0, 'crates/brain/src/main.rs'],
    ['alone', 1, 'crates/brain/tests/it/main.rs'],
    ['alone', 0, 'docs/specs/sync.md'],
  ]
  for (const [expected, deletions, path] of rows) assert.equal(laneOf(file(path, { deletions })), expected, path)
})

Test.test('a list hit names the list', () => {
  assert.deepEqual(lane([file('crates/brain-platform/src/fs.rs')], rules).reasons, [
    'stored data: crates/brain-platform/src/fs.rs',
  ])
})

Test.test('over 800 changed lines is stronger and 800 is not', () => {
  assert.equal(laneOf(file('a.rs', { additions: 801 })), 'stronger')
  assert.equal(laneOf(file('a.rs', { additions: 800 })), 'alone')
})

Test.test('an unreadable diff needs Robin', () => {
  assert.equal(lane(null, rules).lane, 'needs-you')
})

Test.test('the engine reads nothing of its own', () => {
  const source = Fs.readFileSync(new URL('decide.mjs', import.meta.url), 'utf8')
  assert.doesNotMatch(source, /\bimport\b|require\(|fetch\(|process\./)
})

Test.test('a test or docs name takes no workflow or action off a list', () => {
  for (const path of ['.github/workflows/x.test.yml', '.github/actions/test/action.yml'])
    assert.equal(lane([{ path, status: 'added', additions: 1, deletions: 0 }], rules).lane, 'needs-you', path)
})
