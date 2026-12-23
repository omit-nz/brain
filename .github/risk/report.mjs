import { execFileSync } from 'node:child_process'
import { appendFileSync, readFileSync, realpathSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const STATUS = { A: 'added', M: 'modified', D: 'removed', R: 'renamed', T: 'removed' }

// `git diff -z`: --name-status gives a letter then one path, two for a rename. --numstat gives "added TAB deleted TAB
// path", and for a rename leaves the path empty with both names following. A binary file counts "-".
export function filesFrom(nameStatusZ, numstatZ) {
  const counts = new Map()
  const stats = numstatZ.split('\0')
  for (let i = 0; stats[i]; i++) {
    const [added, deleted, ...rest] = stats[i].split('\t')
    const path = rest.join('\t') || stats[(i += 2)]
    counts.set(
      path,
      added === '-' ? { additions: 0, deletions: 0, binary: true } : { additions: +added, deletions: +deleted },
    )
  }
  const names = nameStatusZ.split('\0')
  const files = []
  for (let i = 0; names[i]; i++) {
    const status = STATUS[names[i][0]]
    if (!status) throw new Error(`git status ${names[i]} is not one the report knows`)
    const previousPath = status === 'renamed' ? names[++i] : undefined
    const path = names[++i]
    if (!counts.has(path)) throw new Error(`git gave no line count for ${path}`)
    files.push({ path, ...(previousPath && { previousPath }), status, ...counts.get(path) })
  }
  return files
}

// Everything is loaded in here, so a broken rule, module or diff is a lane and never a failed step.
async function decide(base, head) {
  const { lane } = await import('./decide.mjs')
  const root = fileURLToPath(new URL('../..', import.meta.url))
  const rules = JSON.parse(readFileSync(new URL('rules.json', import.meta.url), 'utf8'))
  let guarded
  if (rules.guarded) {
    guarded = (await import(pathToFileURL(join(root, rules.guarded)))).isProtected
    if (typeof guarded !== 'function') throw new Error(`${rules.guarded} exports no isProtected`)
  }
  const diff = kind =>
    execFileSync('git', ['diff', '-z', '-M', '--no-ext-diff', '--no-textconv', kind, `${base}...${head}`, '--'], {
      cwd: root,
      encoding: 'utf8',
      maxBuffer: 64 * 1024 * 1024,
    })
  return lane(filesFrom(diff('--name-status'), diff('--numstat')), rules, guarded)
}

async function main([base, head]) {
  const result = await decide(base, head).catch(error => ({
    lane: 'needs-you',
    reasons: [
      `the report could not be made: ${typeof error?.message === 'string' ? error.message.split('\n')[0] : 'not an Error'}`,
    ],
  }))
  // A path is the PR author's text: it must not start a line of its own, be read as Markdown in the summary, or be
  // taken by the runner as a command (it looks for "##[" anywhere in a line).
  const lines = result.reasons.map(r => `- \`${r.replace(/[\x00-\x1f`]/g, '?').replaceAll('##[', '##?')}\``)
  const text = [`risk (report only): ${result.lane}`, ...lines, ''].join('\n')
  process.stdout.write(text)
  try {
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, text)
  } catch (error) {
    console.error(`risk: the summary could not be written: ${error.message}`)
  }
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url))
  await main(process.argv.slice(2))
