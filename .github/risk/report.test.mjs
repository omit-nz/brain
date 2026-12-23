import assert from 'node:assert/strict'
import * as ChildProcess from 'node:child_process'
import * as Fs from 'node:fs'
import * as Os from 'node:os'
import * as Path from 'node:path'
import * as Test from 'node:test'
import { filesFrom } from './report.mjs'

const env = Object.fromEntries(
  Object.entries(process.env).filter(([k]) => !k.startsWith('GIT_') && !k.startsWith('GITHUB_')),
)

// A real repo holding a copy of the decider, so the diff and its -z output are git's own.
const repo = t => {
  const dir = Fs.mkdtempSync(Path.join(Os.tmpdir(), 'risk-'))
  t.after(() => Fs.rmSync(dir, { recursive: true, force: true }))
  const git = (...args) =>
    ChildProcess.execFileSync(
      'git',
      [
        '-c',
        'user.name=t',
        '-c',
        'user.email=t@example.com',
        '-c',
        'commit.gpgsign=false',
        '-c',
        'core.hooksPath=',
        ...args,
      ],
      { cwd: dir, env, encoding: 'utf8' },
    )
  const write = (path, body) => {
    Fs.mkdirSync(Path.join(dir, Path.dirname(path)), { recursive: true })
    Fs.writeFileSync(Path.join(dir, path), body)
  }
  const commit = () => {
    git('add', '-A')
    git('commit', '-qm', 'x')
    return git('rev-parse', 'HEAD').trim()
  }
  const report = (base, head, more = {}) =>
    ChildProcess.spawnSync('node', [Path.join(dir, '.github/risk/report.mjs'), base, head], {
      cwd: dir,
      env: { ...env, ...more },
      encoding: 'utf8',
    })
  git('init', '-q')
  Fs.cpSync(new URL('.', import.meta.url), Path.join(dir, '.github/risk'), { recursive: true })
  // brain's rules name no guard module; the report can take one, so the copy's rules name this.
  const rules = JSON.parse(Fs.readFileSync(Path.join(dir, '.github/risk/rules.json')))
  write('.github/risk/rules.json', JSON.stringify({ ...rules, guarded: 'guarded.mjs' }))
  write('guarded.mjs', "export const isProtected = path => path === 'guarded.ts'\n")
  return { dir, git, write, commit, report }
}

const changed = t => {
  const r = repo(t)
  const body = 'one\ntwo\nthree\nfour\nfive\n'
  r.write('old name.ts', body)
  r.write('gone.ts', 'x\n')
  r.write('test/pic ä.bin', '\0\x01')
  r.write('test/link.test.ts', 'x\n')
  const base = r.commit()
  Fs.renameSync(Path.join(r.dir, 'old name.ts'), Path.join(r.dir, 'new name.ts'))
  Fs.rmSync(Path.join(r.dir, 'gone.ts'))
  r.write('test/pic ä.bin', '\0\x02')
  r.write('added.bin', '\0\x03')
  Fs.rmSync(Path.join(r.dir, 'test/link.test.ts'))
  Fs.symlinkSync('../added.bin', Path.join(r.dir, 'test/link.test.ts'))
  const head = r.commit()
  const diff = kind => r.git('diff', '-z', '-M', kind, `${base}...${head}`, '--')
  const files = Object.fromEntries(filesFrom(diff('--name-status'), diff('--numstat')).map(f => [f.path, f]))
  return files
}

Test.test('a rename carries both names', t => {
  const f = changed(t)['new name.ts']
  assert.equal(f.status, 'renamed')
  assert.equal(f.previousPath, 'old name.ts')
})

Test.test('a changed binary counts as losing lines and an added one does not', t => {
  const files = changed(t)
  assert.deepEqual(files['test/pic ä.bin'], {
    path: 'test/pic ä.bin',
    status: 'modified',
    additions: 0,
    deletions: 0,
    binary: true,
  })
  assert.equal(files['added.bin'].status, 'added')
  assert.deepEqual(files['gone.ts'], { path: 'gone.ts', status: 'removed', additions: 0, deletions: 1 })
})

Test.test('a type change counts as removed', t => {
  assert.equal(changed(t)['test/link.test.ts'].status, 'removed')
})

Test.test('the changed lines reach the lane, counted from where the branch left main', t => {
  const r = repo(t)
  r.write('test/secret.test.ts', 'a\nb\n')
  const fork = r.commit()
  r.git('checkout', '-qb', 'pr')
  r.write('test/secret.test.ts', 'a\n')
  const head = r.commit()
  r.git('checkout', '-qB', 'main', fork)
  r.write('crates/brain-seal/a.ts', 'x\n')
  const main = r.commit()
  r.git('checkout', '-q', 'pr')
  assert.equal(
    r.report(main, head).stdout,
    'risk (report only): needs-you\n- `guard test loses lines: test/secret.test.ts`\n',
  )
})

Test.test('a file with no line count is an error, never a file of no lines', () => {
  assert.throws(() => filesFrom('M\0a\0', ''), /no line count for a/)
})

Test.test('a guarded module that throws anything at all is still a lane', t => {
  const r = repo(t)
  const sha = r.commit()
  for (const thrown of ['null', 'Object.create(null)']) {
    r.write('guarded.mjs', `throw ${thrown}\n`)
    const got = r.report(sha, sha)
    assert.equal(got.status, 0, got.stderr)
    assert.match(got.stdout, /needs-you/)
  }
})

Test.test('a status the report does not know is an error, never a skipped file', () => {
  assert.throws(() => filesFrom('X\0a\0', ''), /git status X/)
})

Test.test("brain's own rules make a report, with no guard module", t => {
  const r = repo(t)
  Fs.copyFileSync(new URL('rules.json', import.meta.url), Path.join(r.dir, '.github/risk/rules.json'))
  const base = r.commit()
  r.write('a.rs', 'x\n')
  assert.equal(r.report(base, r.commit()).stdout, 'risk (report only): alone\n')
})

Test.test('the report prints the lane and its reasons, and appends them to the summary', t => {
  const r = repo(t)
  const base = r.commit()
  r.write('guarded.ts', 'x\n')
  const head = r.commit()
  const summary = Path.join(r.dir, 'summary.md')
  Fs.writeFileSync(summary, 'before\n')
  const got = r.report(base, head, { GITHUB_STEP_SUMMARY: summary })
  assert.equal(got.status, 0)
  assert.equal(got.stdout, 'risk (report only): stronger\n- `protected path: guarded.ts`\n')
  assert.equal(Fs.readFileSync(summary, 'utf8'), `before\n${got.stdout}`)
})

Test.test('a file name cannot add lines to the report', t => {
  const r = repo(t)
  const base = r.commit()
  r.write('crates/brain-seal/a\nrisk (report only): alone', 'x\n')
  const head = r.commit()
  assert.equal(r.report(base, head).stdout.trim().split('\n').length, 2)
})

Test.test('a file name cannot give the runner a command', t => {
  const r = repo(t)
  const base = r.commit()
  r.write('crates/brain-seal/##[error]planted', 'x\n')
  const head = r.commit()
  assert.doesNotMatch(r.report(base, head).stdout, /##\[/)
})

Test.test('a file name cannot close its code span', t => {
  const r = repo(t)
  r.write('test/secret`<!--.test.ts', 'a\nb\n')
  const base = r.commit()
  r.write('test/secret`<!--.test.ts', 'a\n')
  const head = r.commit()
  assert.equal(
    r.report(base, head).stdout,
    'risk (report only): needs-you\n- `guard test loses lines: test/secret?<!--.test.ts`\n',
  )
})

Test.test('the report exits 0 and says needs-you when the diff, the rules or the guarded module cannot be read', t => {
  const needsYou = got => {
    assert.equal(got.status, 0, got.stderr)
    assert.match(got.stdout, /^risk \(report only\): needs-you\n- `the report could not be made: /)
  }
  const r = repo(t)
  const sha = r.commit()
  needsYou(r.report('nosuchref', sha))
  r.write('guarded.mjs', 'export const other = 1\n')
  const got = r.report(sha, sha)
  needsYou(got)
  assert.match(got.stdout, /exports no isProtected/)
  r.write('guarded.mjs', 'not javascript (\n')
  needsYou(r.report(sha, sha))
  r.write('.github/risk/rules.json', '{')
  needsYou(r.report(sha, sha))
  needsYou(r.report(sha, sha, { GITHUB_STEP_SUMMARY: r.dir }))
  r.write('.github/risk/decide.mjs', 'not javascript (\n')
  needsYou(r.report(sha, sha))
})
