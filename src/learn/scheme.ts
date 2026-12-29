// The files of a Scheme course project. The lessons are top-level Chez Scheme
// programs, one file per lesson in src/, and tests/run.ss loads them all and
// runs their checks in a new Chez, so a pass never depends on the REPL.

import { comment, type Exercise, type Lesson, lessonSource, lessonTests, SCHEME_LESSONS } from "./course";

export function readme(pkg: string): string {
  return `# ${pkg}

A course in Scheme, made by [ZParen](https://github.com/j3aiapps/zparen).
It follows R. Kent Dybvig's *The Scheme Programming Language* (4th edition),
and chapter 4 of *Structure and Interpretation of Computer Programs*.

Open the Learn panel (Help ▸ Learn Lisp) to read each lesson.

- \`src/\` holds a file per lesson. Each exercise starts as a stub; replace it
  with your answer and evaluate it.
- \`tests/\` holds the checks for each exercise. Read them: they say exactly
  what each procedure must do. From this folder, run them all with:

      chez --script tests/run.ss

  or only some of them, by name: \`chez --script tests/run.ss our-length\`.
- Git records your progress. Each lesson is a branch, \`lesson/NN-name\`; each
  passed exercise is a commit with an \`Exercise:\` trailer; a finished lesson
  is merged into \`main\`, and the next lesson's files are added there.
`;
}

export const NOT_WRITTEN = `;;; Each exercise starts as a stub that calls not-written-yet. The tests skip
;;; an exercise while it does, so they show what is left to write.

(define-condition-type &not-written-yet &error
  make-not-written-yet not-written-yet?
  (name not-written-name))

(define (not-written-yet name . arguments)
  (raise (condition
          (make-not-written-yet name)
          (make-who-condition name)
          (make-message-condition "is not written yet. Write it in this lesson's file, then evaluate it"))))
`;

export const SUPPORT = `;;;; Written by ZParen's Learn panel. It runs the checks of each exercise.

(define %tests '())
(define %failures '())

(define (%fail text) (set! %failures (cons text %failures)))

;; (deftest name check ...) adds the test for the exercise that defines NAME.
(define-syntax deftest
  (syntax-rules ()
    [(_ name check ...)
     (set! %tests (append %tests (list (cons 'name (lambda () check ... (void))))))]))

;; (is test) fails when TEST is false. Written (is (equal? expected actual)),
;; or with = eqv? eq? string=? or char=?, it says what ACTUAL gave.
(define-syntax is
  (lambda (x)
    (syntax-case x ()
      [(_ (compare expected actual))
       (and (identifier? #'compare)
            (memq (syntax->datum #'compare) '(equal? eqv? eq? = string=? char=?)))
       #'(let ([want expected] [got actual])
           (unless (compare want got)
             (%fail (format "~s gave ~s, not ~s." 'actual got want))))]
      [(_ test)
       #'(unless test (%fail (format "~s is false." 'test)))])))

;; (is-false test) fails when TEST is true.
(define-syntax is-false
  (syntax-rules ()
    [(_ test) (let ([got test])
                (when got (%fail (format "~s gave ~s, not #f." 'test got))))]))

;; (signals expr) fails unless EXPR raises an exception.
(define-syntax signals
  (syntax-rules ()
    [(_ expr)
     (unless (guard (c [(not-written-yet? c) (raise c)] [#t #t]) expr #f)
       (%fail (format "~s raised no exception." 'expr)))]))

(define (%condition-text c)
  (if (condition? c)
      (call-with-string-output-port (lambda (p) (display-condition c p)))
      (format "Non-condition object raised: ~s" c)))

;; Runs THUNK for at most SECONDS, and while Chez holds less than MEMORY bytes.
;; Answers its value, or the symbol timeout or memory.
(define (%limited seconds memory thunk)
  (let ([deadline (+ (real-time) (* 1000 seconds))])
    (let loop ([engine (make-engine thunk)])
      (engine 20000
        (lambda (ticks . values) (if (null? values) (void) (car values)))
        (lambda (next)
          (cond [(> (real-time) deadline) 'timeout]
                [(> (current-memory-bytes) memory) 'memory]
                [else (loop next)]))))))

(define (%join lines)
  (if (null? (cdr lines)) (car lines) (string-append (car lines) "\\n" (%join (cdr lines)))))

;; The outcome of the test for NAME: (status message).
(define (%run name thunk)
  (set! %failures '())
  (collect (collect-maximum-generation))
  (guard (c [(not-written-yet? c)
             (list 'skipped (format "~a is not written yet." (not-written-name c)))]
            [#t (list 'failed (%condition-text c))])
    (let ([result (parameterize ([current-output-port (open-output-string)])
                    (%limited 5 (* 1024 1024 1024) thunk))])
      (cond [(eq? result 'timeout)
             (list 'failed (format "~a did not finish in 5 seconds. Is there an endless loop?" name))]
            [(eq? result 'memory)
             (list 'failed (format "~a ran out of memory. Is there a recursion that never stops?" name))]
            [(pair? %failures) (list 'failed (%join (reverse %failures)))]
            [else (list 'passed "")]))))

;; Loads FILE, answering #f, or what went wrong as text.
(define (%load file)
  (guard (c [#t (%condition-text c)])
    (case (parameterize ([current-output-port (open-output-string)])
            (%limited 5 (* 1024 1024 1024) (lambda () (load file) 'loaded)))
      [(loaded) #f]
      [(timeout) "It did not finish loading in 5 seconds. Is there an endless loop?"]
      [else "It ran out of memory while loading. Is there a recursion that never stops?"])))

;; Loads each lesson in LESSONS, then runs the tests the command line names,
;; or every test. With --zparen first, it writes a line per test for ZParen.
(define (run-course lessons)
  (let* ([args (command-line-arguments)]
         [zparen? (and (pair? args) (string=? (car args) "--zparen"))]
         [names (map string->symbol (if zparen? (cdr args) args))]
         ;; In order: Chez's map may call its procedure in any order.
         [problems
          (let load-each ([files (append '("src/not-written.ss")
                                         (map (lambda (l) (string-append "src/" l ".ss")) lessons)
                                         (map (lambda (l) (string-append "tests/" l ".ss")) lessons))]
                          [found '()])
            (if (null? files)
                (reverse found)
                (let ([problem (%load (car files))])
                  (load-each (cdr files) (if problem (cons (cons (car files) problem) found) found)))))]
         [failed 0])
    (for-each (lambda (p)
                (if zparen?
                    (begin (display "ZPAREN-LOAD ") (write (list (car p) (cdr p))) (newline))
                    (begin (display "Could not load ") (display (car p)) (display ": ")
                           (display (cdr p)) (newline))))
              problems)
    (for-each
     (lambda (t)
       (when (or (null? names) (memq (car t) names))
         (let ([outcome (%run (car t) (cdr t))])
           (unless (eq? (car outcome) 'passed) (set! failed (+ failed 1)))
           (if zparen?
               (begin (display "ZPAREN-RESULT ") (write (cons (car t) outcome)) (newline))
               (begin (display (case (car outcome) [(passed) "PASS "] [(skipped) "SKIP "] [else "FAIL "]))
                      (display (car t))
                      (unless (string=? (cadr outcome) "") (display ": ") (display (cadr outcome)))
                      (newline))))))
     %tests)
    (exit (if (and (zero? failed) (null? problems)) 0 1))))
`;

/** tests/run.ss, which loads the lessons in REACHED and runs their tests. */
export function runFile(reached: Lesson[]): string {
  return `;;;; Written by ZParen's Learn panel, which adds each lesson here as you reach it.
;;;; From the project's folder, run every test with
;;;;   chez --script tests/run.ss
;;;; or only some, by name: chez --script tests/run.ss our-length

(load "tests/support.ss")

(run-course
 '(${reached.map((l) => JSON.stringify(l.id)).join("\n   ")}))
`;
}

export function sourceFile(l: Lesson): string {
  const head = `;;;; Lesson ${l.number}: ${l.title}
;;;; Read the lesson in ZParen's Learn panel.${l.reading ? ` ${l.reading}.` : ""}
`;
  const given = l.given
    ? [`;;; Provided code${l.project ? ` for the ${l.project.toLowerCase()}` : ""}. Read it: the exercises below use it.\n;;; Change it only where an exercise asks you to.\n\n${l.given}\n`]
    : [];
  const exercise = (e: Exercise) =>
    [`;;; Exercise ${e.label}: ${e.title}${e.fix ? " (fix this code)" : ""}`, comment(e.prompt), e.stub].filter(Boolean).join("\n") + "\n";
  return [head, ...given, ...l.exercises.map(exercise)].join("\n");
}

const indent = (text: string, by: string) => text.split("\n").map((l) => (l ? by + l : l)).join("\n");

export function testFile(l: Lesson): string {
  const head = `;;;; Lesson ${l.number}: ${l.title}. The checks of its exercises.
`;
  const tests = l.exercises.map((e) => `;; Exercise ${e.label}: ${e.title}\n(deftest ${e.name}\n${indent(e.check, "  ")})\n`);
  return [head, ...tests].join("\n");
}

/** Every file a new Scheme course project starts with, lesson 1 included. */
export function startingFiles(pkg: string): { path: string; content: string }[] {
  const first = SCHEME_LESSONS[0];
  return [
    { path: ".zparen-course", content: `${JSON.stringify({ version: 1, package: pkg, course: "scheme" })}\n` },
    { path: "README.md", content: readme(pkg) },
    { path: ".gitignore", content: "*.so\n*.wpo\n" },
    { path: "src/not-written.ss", content: NOT_WRITTEN },
    { path: lessonSource(first), content: sourceFile(first) },
    { path: "tests/support.ss", content: SUPPORT },
    { path: "tests/run.ss", content: runFile([first]) },
    { path: lessonTests(first), content: testFile(first) },
  ];
}

export type SchemeResult = { status: "passed" | "failed" | "skipped"; message: string };

/** A string as Chez's write prints it, read back. */
function unescape(literal: string): string {
  return literal.slice(1, -1).replace(/\\(x[0-9a-fA-F]+;|.)/g, (_, e: string) => {
    if (e[0] === "x" && e.length > 1) return String.fromCodePoint(parseInt(e.slice(1, -1), 16));
    return ({ n: "\n", t: "\t", r: "\r", a: "\x07", b: "\b", f: "\f", v: "\v", "0": "\0" } as Record<string, string>)[e] ?? e;
  });
}

/** What tests/run.ss --zparen printed: each test's outcome by name, and the files that did not load. */
export function parseRun(output: string): { results: Map<string, SchemeResult>; problems: { file: string; message: string }[] } {
  const string = String.raw`("(?:[^"\\]|\\.)*")`;
  const results = new Map<string, SchemeResult>();
  for (const m of output.matchAll(new RegExp(String.raw`^ZPAREN-RESULT \((\S+) (passed|failed|skipped) ${string}\)$`, "gm"))) {
    results.set(m[1], { status: m[2] as SchemeResult["status"], message: unescape(m[3]) });
  }
  const problems = [...output.matchAll(new RegExp(String.raw`^ZPAREN-LOAD \(${string} ${string}\)$`, "gm"))].map((m) => ({ file: unescape(m[1]), message: unescape(m[2]) }));
  return { results, problems };
}
