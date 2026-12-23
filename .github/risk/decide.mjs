const TEST = /\.test\.[a-z]+$|(^|\/)(test|tests|__tests__)\//
// The repo's other test layouts. They count when a test loses lines, never to let a file past a list.
const OTHER_TEST = /\.spec\.|_test\.|(^|\/)(e2e|Tests|UITests)\/|Tests?\.swift$|(^|\/)tests\.rs$/
const DOC = /\.(md|txt)$/

// GitHub runs every workflow and action under .github/, and a migration runner every file in its folder, whatever the
// name says.
const RUN_BY_FOLDER = /^\.github\/|(^|\/)migrations\//
const exempt = n => TEST.test(n) && !RUN_BY_FOLDER.test(n)
const isAnyTest = n => TEST.test(n) || OTHER_TEST.test(n)
const on = (patterns, name) => patterns.some(r => r.test(name))
const regexes = sources => sources.map(s => new RegExp(s))
const losesLines = f =>
  f.deletions > 0 || f.status === 'removed' || f.status === 'renamed' || (f.binary && f.status === 'modified')

// One line per rule, whatever the number of files that hit it. A rename is judged by both of its names.
const hits = (files, checks) =>
  checks.flatMap(([rule, matches]) => {
    const paths = files.flatMap(f => [f.path, f.previousPath].find(n => n && matches(n, f)) ?? [])
    if (!paths.length) return []
    return [`${rule}: ${paths[0]}${paths.length > 1 ? ` (${paths.length} files)` : ''}`]
  })

export function lane(files, rules, guarded = () => false) {
  if (files === null) return { lane: 'needs-you', reasons: ['the diff cannot be read'] }

  const lists = rules.lists.map(l => ({ ...l, paths: regexes(l.paths) }))
  const guardTest = new RegExp(rules.guardTest, 'i')
  const strongerTest = rules.strongerTest && new RegExp(rules.strongerTest, 'i')
  const strongerPaths = regexes(rules.strongerPaths)

  const needsYou = hits(files, [
    ...lists.map(l => [l.name, n => !exempt(n) && (l.docs || !DOC.test(n)) && on(l.paths, n)]),
    [
      'guard test loses lines',
      (n, f) => isAnyTest(n) && losesLines(f) && (guardTest.test(n) || lists.some(l => on(l.paths, n))),
    ],
  ])
  if (needsYou.length) return { lane: 'needs-you', reasons: needsYou }

  const stronger = hits(files, [
    ['protected path', n => !DOC.test(n) && guarded(n)],
    ['strong path', n => !exempt(n) && (rules.strongerDocs || !DOC.test(n)) && on(strongerPaths, n)],
    ['test loses lines', (n, f) => isAnyTest(n) && losesLines(f) && strongerTest?.test(n)],
  ])
  const changed = files.reduce((sum, f) => sum + f.additions + f.deletions, 0)
  if (changed > rules.maxLines) stronger.push(`over ${rules.maxLines} changed lines: ${changed}`)
  return stronger.length ? { lane: 'stronger', reasons: stronger } : { lane: 'alone', reasons: [] }
}
