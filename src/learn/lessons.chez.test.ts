// Every Scheme lesson's tests, run by Chez through tests/run.ss, as the Learn
// panel runs them, against three versions of the learner's files: the stubs,
// which must skip; wrong answers, which must fail; and the lessons' own
// solutions, which must pass. Code to fix must fail with every other exercise
// solved. Each project's solutions must also pass with only its own lessons,
// since a project can be started on its own. Every name a lesson defines must
// be new to Chez and to the course: the lessons share one top level. Set
// ZPAREN_SCHEME_LESSONS to a range such as 05-09 to run some lessons only.
// It is skipped where Chez is not installed.

import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, expect, it } from "vitest";
import { lessonSource, lessonTests, projectLessons, SCHEME_LESSONS, type Exercise, type Lesson } from "./course";
import { NOT_WRITTEN, parseRun, runFile, sourceFile, SUPPORT, testFile } from "./scheme";

const CHEZ = ["chez", "chezscheme", "scheme"].find((p) => spawnSync(p, ["--version"]).status === 0) ?? null;

/** The lessons ZPAREN_SCHEME_LESSONS names, as "NN-MM", or all of them. */
function chosen(): Lesson[] {
  const range = /^(\d+)-(\d+)$/.exec(process.env.ZPAREN_SCHEME_LESSONS ?? "");
  return range ? SCHEME_LESSONS.filter((l) => l.number >= Number(range[1]) && l.number <= Number(range[2])) : SCHEME_LESSONS;
}

type Variant = "stub" | "wrong" | "solution" | "broken";

/** What the learner's file holds for exercise E in VARIANT. A wrong answer exists but answers #f. */
function answer(e: Exercise, variant: Variant): string {
  if (variant === "solution" || (variant === "broken" && !e.fix)) return e.solution;
  return variant === "wrong" ? e.stub.replace(/\(not-written-yet\s+'[^()]*\)/g, "#f") : e.stub;
}

function run(variant: Variant, lessons: Lesson[]) {
  const root = mkdtempSync(join(tmpdir(), `zparen-scheme-${variant}-`));
  try {
    const files: [string, string][] = [
      ["src/not-written.ss", NOT_WRITTEN],
      ["tests/support.ss", SUPPORT],
      ["tests/run.ss", runFile(lessons)],
    ];
    for (const l of lessons) {
      const answered: Lesson = { ...l, exercises: l.exercises.map((e) => ({ ...e, stub: answer(e, variant) })) };
      files.push([lessonSource(l), sourceFile(answered)], [lessonTests(l), testFile(l)]);
    }
    for (const [path, content] of files) {
      mkdirSync(dirname(join(root, path)), { recursive: true });
      writeFileSync(join(root, path), content);
    }
    const out = spawnSync(CHEZ!, ["--script", "tests/run.ss", "--zparen"], { cwd: root, encoding: "utf8", timeout: 600_000, maxBuffer: 64 * 1024 * 1024 });
    return parseRun(out.stdout);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

/** Every name a lesson's given code or exercises define at the top level. */
function definedNames(l: Lesson): string[] {
  const code = [l.given ?? "", ...l.exercises.map((e) => e.solution)].join("\n");
  return [...code.matchAll(/^\(\s*define(?:-syntax|-record-type)?\s+\(?\s*([^\s()[\]]+)/gm)].map((m) => m[1]);
}

describe.skipIf(!CHEZ)("every Scheme lesson, run by Chez", () => {
  const lessons = chosen();
  const exercises = lessons.flatMap((l) => l.exercises.map((e) => ({ lesson: l, e })));

  it("defines only names that Chez and the other lessons do not", () => {
    const names = SCHEME_LESSONS.flatMap((l) => definedNames(l).map((name) => ({ name, where: l.id })));
    const seen = new Map<string, string>();
    const twice = names.filter(({ name, where }) => (seen.has(name) && seen.get(name) !== where ? true : (seen.set(name, where), false)));
    expect(twice.map((n) => `${n.name} in ${seen.get(n.name)} and ${n.where}`)).toEqual([]);
    const list = [...seen.keys()].map((n) => `|${n}|`).join(" ");
    const out = execFileSync(CHEZ!, ["-q"], {
      input: `(for-each (lambda (s) (when (top-level-bound? s (scheme-environment)) (display s) (newline))) '(${list}))`,
      encoding: "utf8",
    });
    expect(out.trim().split("\n").filter(Boolean)).toEqual([]);
  });

  it("loads every lesson's file before any test file, in order", () => {
    // Each test uses its lesson's macro at load time, so a test file read before its source would not expand.
    const fake = Array.from({ length: 8 }, (_, i) => {
      const id = `${String(i + 1).padStart(2, "0")}-order`;
      const name = `order-macro-${i + 1}`;
      return { ...SCHEME_LESSONS[0], id, number: i + 1, given: null, exercises: [{ ...SCHEME_LESSONS[0].exercises[0], name, stub: `(define-syntax ${name} (syntax-rules () [(_ x) (list x ${i + 1})]))`, check: `(is (equal? '(a ${i + 1}) (${name} 'a)))` }] };
    });
    const { results, problems } = run("stub", fake);
    expect(problems).toEqual([]);
    expect(fake.map((l) => results.get(l.exercises[0].name)?.status)).toEqual(fake.map(() => "passed"));
  });

  const names: Record<Variant, string> = {
    stub: "skips the stubs",
    wrong: "fails wrong answers",
    solution: "passes the solutions",
    broken: "fails code to fix, with every other exercise solved",
  };
  const want = (e: Exercise, variant: Variant): string[] =>
    ({ stub: e.fix ? ["skipped", "failed"] : ["skipped"], wrong: ["failed"], solution: ["passed"], broken: [e.fix ? "failed" : "passed"] })[variant];
  for (const variant of ["stub", "wrong", "solution", "broken"] as const) {
    it(names[variant], () => {
      const { results, problems } = run(variant, lessons);
      // A stub file loads: only the solutions may fail to, and they must not.
      expect(problems.map((p) => `${p.file}: ${p.message}`)).toEqual([]);
      const wrong = exercises
        .map(({ lesson, e }) => ({ where: `${lesson.id} ${e.label} ${e.name}`, want: want(e, variant), got: results.get(e.name) }))
        .filter((r) => !r.got || !r.want.includes(r.got.status))
        .map((r) => `${r.where}: ${r.got ? `${r.got.status} ${r.got.message}` : "did not run"}`);
      expect(wrong).toEqual([]);
    }, 600_000);
  }

  const projects = [...new Set(lessons.map((l) => l.project).filter((p): p is string => !!p))];
  for (const project of projects) {
    it(`passes the ${project.toLowerCase()} project's solutions with only its own lessons`, () => {
      const own = projectLessons(SCHEME_LESSONS.find((l) => l.project === project)!);
      const { results, problems } = run("solution", own);
      expect(problems.map((p) => `${p.file}: ${p.message}`)).toEqual([]);
      const wrong = own
        .flatMap((l) => l.exercises.map((e) => ({ where: `${l.id} ${e.label} ${e.name}`, got: results.get(e.name) })))
        .filter((r) => r.got?.status !== "passed")
        .map((r) => `${r.where}: ${r.got ? `${r.got.status} ${r.got.message}` : "did not run"}`);
      expect(wrong).toEqual([]);
    }, 600_000);
  }
});
