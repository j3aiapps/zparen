---
title: Analyze, then run
level: master
reading: SICP, section 4.1.7
project: Evaluator
---
`mc-eval` looks at the syntax of an expression every time it evaluates it.
Call a procedure a thousand times, and it takes the body apart a thousand
times, to find again that the body is an `if` whose test is a call. That
work gives the same answer every time.

This lesson splits evaluation in two. **Analysis** looks at an expression
once and returns an **execution procedure**, a Scheme procedure of one
environment. **Execution** calls it, as often as needed. All the
examining of syntax happens in analysis. The new evaluator's names start
with `an-`.

### Analysis builds closures

Here is the idea on the small calculator of lesson 20. `prepare` reads the
expression once and returns a procedure. Running that procedure does only
arithmetic: it never looks at a symbol or a list again.

```scheme
(letrec ([prepare
          (lambda (exp)
            (if (number? exp)
                (lambda () exp)
                (let ([op (if (eq? (car exp) '+) + *)]
                      [parts (map prepare (cdr exp))])
                  (lambda () (apply op (map (lambda (part) (part)) parts))))))])
  (let ([run (prepare '(+ 1 (* 2 3) 4))])
    (list (run) (run))))
```

### The provided code

The analyzer has a table of its own, like the one in lesson 20. Its entries
are **analyzers**: each takes an expression and returns an execution
procedure. The analyzer uses lesson 20's environments and primitives as
they are. A compound procedure is a new record, `an-closure`, because its
body is now an execution procedure, not a list of expressions.

```given
;;; The analyzer's table, from each keyword to its analyzer: a
;;; procedure that takes an expression and returns an execution
;;; procedure, a procedure of one environment.
(define an-analyzers (make-eq-hashtable))

(define (an-analyzer! keyword analyzer)
  (hashtable-set! an-analyzers keyword analyzer))

;; The analyzer for KEYWORD, or #f when KEYWORD names no special form.
(define (an-analyzer keyword)
  (and (symbol? keyword) (hashtable-ref an-analyzers keyword #f)))

;;; A compound procedure. Its body is one execution procedure.
(define-record-type an-closure (fields params body env))

(record-writer (record-type-descriptor an-closure)
  (lambda (r port wr) (display "#<analyzed procedure>" port)))

;;; Evaluates EXP in ENV: analyze, then run.
(define (an-eval exp env)
  ((an-analyze exp) env))

;;; Runs a program, a list of expressions, in a new global environment.
;;; The whole program is analyzed before any of it runs.
(define (an-run exps)
  ((an-analyze-sequence exps) (make-global-env)))

(an-analyzer! 'quote
  (lambda (exp)
    (let ([datum (cadr exp)])
      (lambda (env) datum))))

(an-analyzer! 'set!
  (lambda (exp)
    (let ([name (cadr exp)]
          [value (an-analyze (caddr exp))])
      (lambda (env) (mc-assign! name (value env) env)))))

(an-analyzer! 'define
  (lambda (exp)
    (let ([name (mc-definition-name exp)]
          [value (an-analyze (mc-definition-value exp))])
      (lambda (env) (mc-define! name (value env) env) name))))

(an-analyzer! 'begin (lambda (exp) (an-analyze-sequence (cdr exp))))

;; The exercises write these. lambda scans out internal definitions
;; first, with lesson 21's mc-scan-out-defines.
(an-analyzer! 'if (lambda (exp) (an-analyze-if exp)))
(an-analyzer! 'lambda
  (lambda (exp)
    (an-analyze-lambda
     `(lambda ,(cadr exp) ,@(mc-scan-out-defines (cddr exp))))))

;; Derived forms: analyze the translation from lesson 21.
(an-analyzer! 'let (lambda (exp) (an-analyze (mc-let->combination exp))))
(an-analyzer! 'cond (lambda (exp) (an-analyze (mc-cond->if exp))))
(an-analyzer! 'and (lambda (exp) (an-analyze (mc-and->if exp))))
(an-analyzer! 'or (lambda (exp) (an-analyze (mc-or->if exp))))

;;; (counted exp) means exp. Analyzing it adds one to
;;; an-analysis-count, so a check can see how often analysis runs.
(define an-analysis-count 0)

(an-analyzer! 'counted
  (lambda (exp)
    (set! an-analysis-count (+ an-analysis-count 1))
    (an-analyze (cadr exp))))
```

An analyzer from the table returns a procedure. Nothing runs until you call
it with an environment:

```scheme
(let ([run ((an-analyzer 'quote) '(quote (a b)))])
  (list (procedure? run) (run (make-global-env))))
```

### What moves to analysis

Analysis does each job that depends only on the text: choose the kind of
expression, take the parts apart, and analyze each part. Execution does
each job that depends on the environment: look up a variable, call a
procedure, make a closure. A variable is a good test. Analysis cannot know
its value, but it can know that it is a variable, so the execution
procedure only looks it up.

Derived forms cost nothing at run time now. The translation from lesson 21
happens once, during analysis, and execution never sees a `let`.

```scheme
(map (lambda (k) (procedure? (an-analyzer k))) '(let cond and or))
```

## Exercise: Analyze

Define `(an-analyze exp)`, which returns the execution procedure for the
expression `exp`:

- A self-evaluating `exp` gives `(lambda (env) exp)`.
- A symbol gives a procedure that looks the symbol up in `env` with
  `mc-lookup`. Look it up when the procedure runs, not before.
- A pair whose first element has an analyzer goes to that analyzer.
- Any other pair is a call: `(an-analyze-application exp)`, which you
  write in the next exercise.
- Anything else is an error, raised during analysis:
  `(error 'an-analyze "unknown expression" exp)`.

```stub
(define (an-analyze exp)
  (not-written-yet 'an-analyze))
```

```hint
It has the shape of your `mc-eval`. The difference is that each clause
returns a `(lambda (env) ...)` or another analyzer's result, instead of a
value.
```

```solution
(define (an-analyze exp)
  (cond [(mc-self-evaluating? exp) (lambda (env) exp)]
        [(symbol? exp) (lambda (env) (mc-lookup exp env))]
        [(and (pair? exp) (an-analyzer (car exp))) ((an-analyzer (car exp)) exp)]
        [(pair? exp) (an-analyze-application exp)]
        [else (error 'an-analyze "unknown expression" exp)]))
```

```check
(let ([env (mc-extend-env '(x) '(9) (make-global-env))])
  (is (equal? 42 ((an-analyze 42) env)))
  (is (equal? "hi" (an-eval "hi" env)))
  (is (equal? 9 ((an-analyze 'x) env)))
  (is (equal? '(a b) (an-eval '(quote (a b)) env)))
  (is (mc-primitive? (an-eval 'car env)))
  (is (procedure? (an-analyze 'nowhere)))
  (signals ((an-analyze 'nowhere) env))
  (let ([run (an-analyze 'x)])
    (mc-assign! 'x 10 env)
    (is (equal? 10 (run env)))))
```

## Exercise: Calls

Define `(an-analyze-application exp)` and
`(an-execute-application proc args)`.

`an-analyze-application` analyzes the operator and each operand, once.
Its execution procedure runs each of them in `env`, then passes the
procedure and the list of argument values to `an-execute-application`.

`an-execute-application` is the new `mc-apply`. A primitive runs its Chez
procedure on the arguments. An `an-closure` runs its body, an execution
procedure, in its own environment extended with the parameters bound to the
arguments. Anything else is an error:
`(error 'an-execute-application "not a procedure" proc)`.

```stub
(define (an-analyze-application exp)
  (not-written-yet 'an-analyze-application))

(define (an-execute-application proc args)
  (not-written-yet 'an-execute-application))
```

```hint
Analyze outside the `lambda`: `(let ([operator (an-analyze (car exp))]
[operands (map an-analyze (cdr exp))]) (lambda (env) ...))`. Inside, run
each one: `(operator env)`, and `(map (lambda (run) (run env)) operands)`.
```

```solution
(define (an-analyze-application exp)
  (let ([operator (an-analyze (car exp))]
        [operands (map an-analyze (cdr exp))])
    (lambda (env)
      (an-execute-application (operator env)
                              (map (lambda (run) (run env)) operands)))))

(define (an-execute-application proc args)
  (cond [(mc-primitive? proc) (apply (mc-primitive-proc proc) args)]
        [(an-closure? proc)
         ((an-closure-body proc)
          (mc-extend-env (an-closure-params proc) args (an-closure-env proc)))]
        [else (error 'an-execute-application "not a procedure" proc)]))
```

```check
(let ([env (make-global-env)])
  (is (equal? 7 (an-eval '(+ 3 4) env)))
  (is (equal? 11 (an-eval '(+ 1 (* 2 5)) env)))
  (is (equal? 42 (an-execute-application
                  (make-an-closure '(n) (lambda (e) (* 2 (mc-lookup 'n e))) env)
                  '(21))))
  (is (procedure? (an-analyze '(car 5))))
  (signals (an-eval '(car 5) env))
  (signals (an-eval '(5 6) env)))
```

## Exercise: if

Define `(an-analyze-if exp)`. Analyze the test, the `then` part and the
`else` part, once each, during analysis. The execution procedure runs the
test, then runs one branch. When the `else` part is missing, the value of
a false test is `(void)`.

The checks count analyses with the `counted` form from the provided code.

```stub
(define (an-analyze-if exp)
  (not-written-yet 'an-analyze-if))
```

```hint
For a missing `else`, use the execution procedure `(lambda (env) (void))`.
Then the execution procedure is `(lambda (env) (if (test env) (then env)
(else-part env)))`.
```

```solution
(define (an-analyze-if exp)
  (let ([test (an-analyze (cadr exp))]
        [then (an-analyze (caddr exp))]
        [else-part (if (null? (cdddr exp))
                       (lambda (env) (void))
                       (an-analyze (cadddr exp)))])
    (lambda (env)
      (if (test env) (then env) (else-part env)))))
```

```check
(let ([env (make-global-env)])
  (is (eq? 'yes (an-eval '(if (< 1 2) 'yes 'no) env)))
  (is (eq? 'no (an-eval '(if (> 1 2) 'yes 'no) env)))
  (is (equal? 1 (an-eval '(if #t 1 (car '())) env)))
  (is (eq? (void) (an-eval '(if #f 1) env)))
  (set! an-analysis-count 0)
  (let ([run (an-analyze '(if (counted #t) (counted 1) (counted 2)))])
    (is (equal? 3 an-analysis-count))
    (is (equal? 1 (run env)))
    (is (equal? 1 (run env)))
    (is (equal? 3 an-analysis-count))))
```

## Exercise: lambda

Define `(an-analyze-lambda exp)` and `(an-analyze-sequence exps)`.

`an-analyze-sequence` analyzes each expression of the list `exps`. Its
execution procedure runs them in order and returns the last value.

`an-analyze-lambda` analyzes the body of `(lambda params body ...)` once,
as a sequence. Its execution procedure makes an `an-closure` of the
parameters, the analyzed body and `env`. A procedure called many times is
analyzed once.

```stub
(define (an-analyze-lambda exp)
  (not-written-yet 'an-analyze-lambda))

(define (an-analyze-sequence exps)
  (not-written-yet 'an-analyze-sequence))
```

```hint
In `an-analyze-sequence`, analyze with `(map an-analyze exps)` outside the
`lambda`. Inside, loop over the analyzed list with a named `let`, and
return the result of the last one.
```

```solution
(define (an-analyze-lambda exp)
  (let ([params (cadr exp)]
        [body (an-analyze-sequence (cddr exp))])
    (lambda (env) (make-an-closure params body env))))

(define (an-analyze-sequence exps)
  (let ([runs (map an-analyze exps)])
    (lambda (env)
      (let loop ([runs runs])
        (if (null? (cdr runs))
            ((car runs) env)
            (begin ((car runs) env) (loop (cdr runs))))))))
```

```check
(is (equal? 720 (an-run '((define (fact n) (if (= n 0) 1 (* n (fact (- n 1)))))
                          (fact 6)))))
(is (equal? 18 (an-run '((define (twice f x) (f (f x)))
                         (twice (lambda (y) (* y 3)) 2)))))
(is (equal? 6 (an-run '(((lambda (x) (set! x (+ x 1)) x) 5)))))
(is (equal? '(#t #f) (an-run '((define (parity n)
                                 (define (ev? k) (if (= k 0) #t (od? (- k 1))))
                                 (define (od? k) (if (= k 0) #f (ev? (- k 1))))
                                 (list (ev? n) (od? n)))
                               (parity 10)))))
(set! an-analysis-count 0)
(is (eq? 'done (an-run '((define (down n) (if (= n 0) 'done (counted (down (- n 1)))))
                         (down 10)))))
(is (equal? 1 an-analysis-count))
```
