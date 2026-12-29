---
title: Choice and backtracking with amb
level: master
reading: SICP, sections 4.3.1–4.3.3
project: Evaluator
---
The last evaluator adds one special form, `amb`, which makes the language
**nondeterministic**. `(amb 1 2 3)` returns one of 1, 2 and 3. If the
program later finds that the choice was wrong, it goes back and tries the
next one. `(amb)` with no choices **fails**: it says "not this way". You
write what a solution must satisfy, and the evaluator searches for one.
The new names start with `amb-`.

### Search by hand

Without `amb`, a search is a loop that tries each choice and goes on to the
next when a test fails:

```scheme
(let try ([choices '(3 7 8 10)])
  (cond [(null? choices) 'none]
        [(even? (car choices)) (car choices)]
        [else (try (cdr choices))]))
```

With two choices to make, the loops nest. With five, the program is mostly
loops. `amb` writes the loops for you, however many choices there are.

### Success and failure continuations

The evaluator is built on the analyzer of lesson 22, but each execution
procedure takes two more arguments, two procedures:

- `succeed` is called with a value and a failure procedure, when the
  expression has a value.
- `fail` takes no arguments. It is called when the expression has no
  value. It goes back to the latest choice that still has an option left.

These are **continuations**, as in the lesson on continuation-passing
style: they say what to do next. An execution procedure never returns a
value. It calls one of them. Here is a choice point by hand, with plain
Scheme procedures. The success procedure keeps the even numbers, and then
calls `fail` itself to ask for the next choice:

```scheme
(letrec ([choose
          (lambda (items succeed fail)
            (if (null? items)
                (fail)
                (succeed (car items)
                         (lambda () (choose (cdr items) succeed fail)))))])
  (let ([found '()])
    (choose '(1 2 3 4 5)
            (lambda (n fail)
              (when (even? n) (set! found (cons n found)))
              (fail))
            (lambda () (reverse found)))))
```

### The provided code

The provided code has the analyzer's dispatch, sequences and calls, and the
simple special forms. Read `amb-analyze-sequence` and
`amb-get-args`: each passes a new `succeed` to the part before, which
carries on with the part after. `amb-all` runs a program and returns a list
of every value its last expression can have.

```given
;;; The amb evaluator's table, from each keyword to its analyzer. An
;;; execution procedure here is (lambda (env succeed fail) ...).
(define amb-analyzers (make-eq-hashtable))

(define (amb-analyzer! keyword analyzer)
  (hashtable-set! amb-analyzers keyword analyzer))

(define (amb-analyzer keyword)
  (and (symbol? keyword) (hashtable-ref amb-analyzers keyword #f)))

;;; A compound procedure. Its body is one execution procedure.
(define-record-type amb-closure (fields params body env))

(record-writer (record-type-descriptor amb-closure)
  (lambda (r port wr) (display "#<amb procedure>" port)))

(define (amb-analyze exp)
  (cond [(mc-self-evaluating? exp)
         (lambda (env succeed fail) (succeed exp fail))]
        [(symbol? exp)
         (lambda (env succeed fail) (succeed (mc-lookup exp env) fail))]
        [(and (pair? exp) (amb-analyzer (car exp))) ((amb-analyzer (car exp)) exp)]
        [(pair? exp) (amb-analyze-application exp)]
        [else (error 'amb-analyze "unknown expression" exp)]))

;; Runs each expression in order. The value of one is dropped, and its
;; success goes on to the next. A failure goes back into the one before.
(define (amb-analyze-sequence exps)
  (let loop ([runs (map amb-analyze exps)])
    (if (null? (cdr runs))
        (car runs)
        (let ([head (car runs)] [tail (loop (cdr runs))])
          (lambda (env succeed fail)
            (head env (lambda (value fail2) (tail env succeed fail2)) fail))))))

(define (amb-analyze-application exp)
  (let ([operator (amb-analyze (car exp))]
        [operands (map amb-analyze (cdr exp))])
    (lambda (env succeed fail)
      (operator env
                (lambda (proc fail2)
                  (amb-get-args operands env
                                (lambda (args fail3)
                                  (amb-execute-application proc args succeed fail3))
                                fail2))
                fail))))

;; Runs the operands left to right, and succeeds with the list of values.
(define (amb-get-args operands env succeed fail)
  (if (null? operands)
      (succeed '() fail)
      ((car operands) env
       (lambda (arg fail2)
         (amb-get-args (cdr operands) env
                       (lambda (args fail3) (succeed (cons arg args) fail3))
                       fail2))
       fail)))

(define (amb-execute-application proc args succeed fail)
  (cond [(mc-primitive? proc) (succeed (apply (mc-primitive-proc proc) args) fail)]
        [(amb-closure? proc)
         ((amb-closure-body proc)
          (mc-extend-env (amb-closure-params proc) args (amb-closure-env proc))
          succeed fail)]
        [else (error 'amb-execute-application "not a procedure" proc)]))

(amb-analyzer! 'quote
  (lambda (exp)
    (let ([datum (cadr exp)])
      (lambda (env succeed fail) (succeed datum fail)))))

(amb-analyzer! 'lambda
  (lambda (exp)
    (let ([params (cadr exp)]
          [body (amb-analyze-sequence (mc-scan-out-defines (cddr exp)))])
      (lambda (env succeed fail)
        (succeed (make-amb-closure params body env) fail)))))

(amb-analyzer! 'define
  (lambda (exp)
    (let ([name (mc-definition-name exp)]
          [value (amb-analyze (mc-definition-value exp))])
      (lambda (env succeed fail)
        (value env
               (lambda (v fail2) (mc-define! name v env) (succeed name fail2))
               fail)))))

(amb-analyzer! 'begin (lambda (exp) (amb-analyze-sequence (cdr exp))))

;; The exercises write these.
(amb-analyzer! 'if (lambda (exp) (amb-analyze-if exp)))
(amb-analyzer! 'amb (lambda (exp) (amb-analyze-amb exp)))
(amb-analyzer! 'set! (lambda (exp) (amb-analyze-set! exp)))

;; Derived forms: analyze the translation from lesson 21.
(amb-analyzer! 'let (lambda (exp) (amb-analyze (mc-let->combination exp))))
(amb-analyzer! 'cond (lambda (exp) (amb-analyze (mc-cond->if exp))))
(amb-analyzer! 'and (lambda (exp) (amb-analyze (mc-and->if exp))))
(amb-analyzer! 'or (lambda (exp) (amb-analyze (mc-or->if exp))))

;;; Definitions for programs that search. Put them in front of a
;;; program: (amb-all (append amb-prelude program)).
(define amb-prelude
  '((define (require ok) (if ok #t (amb)))
    (define (distinct? items)
      (cond [(null? items) #t]
            [(member (car items) (cdr items)) #f]
            [else (distinct? (cdr items))]))))

;;; Runs a program in a new global environment. Answers the list of
;;; every value of its last expression, in the order they are found.
(define (amb-all exps)
  (let ([found '()])
    ((amb-analyze-sequence exps)
     (make-global-env)
     (lambda (value fail)
       (set! found (cons value found))
       (fail))
     (lambda () 'no-more))
    (reverse found)))
```

A program with no choices has one value:

```scheme
(amb-all '((define x 'hello) (list x (+ 1 2))))
```

### require

`require` comes from `amb-prelude`. It fails unless its argument is true,
so it throws away every choice that does not pass its test. A program then
reads as a list of facts: choose `n` from these, and require that `n` is
even. The evaluator goes back to the latest choice each time a `require`
fails. That order is **depth-first search**.

```scheme
(car amb-prelude)
```

## Exercise: if

Define `(amb-analyze-if exp)`. Analyze the three parts. The execution
procedure runs the test with a success procedure of its own. That
procedure gets the test's value and a failure procedure, `fail2`, and runs
one branch with the original `succeed` and with `fail2`. If the test fails,
the whole `if` fails. When the `else` part is missing, a false test
succeeds with `(void)`.

```stub
(define (amb-analyze-if exp)
  (not-written-yet 'amb-analyze-if))
```

```hint
The execution procedure is
`(lambda (env succeed fail) (test env (lambda (value fail2) ...) fail))`.
Inside, `(if value (then env succeed fail2) (else-part env succeed fail2))`.
```

```solution
(define (amb-analyze-if exp)
  (let ([test (amb-analyze (cadr exp))]
        [then (amb-analyze (caddr exp))]
        [else-part (if (null? (cdddr exp))
                       (lambda (env succeed fail) (succeed (void) fail))
                       (amb-analyze (cadddr exp)))])
    (lambda (env succeed fail)
      (test env
            (lambda (value fail2)
              (if value
                  (then env succeed fail2)
                  (else-part env succeed fail2)))
            fail))))
```

```check
(is (equal? '(yes) (amb-all '((if (< 1 2) 'yes 'no)))))
(is (equal? '(no) (amb-all '((if (> 1 2) 'yes 'no)))))
(is (equal? '(2) (amb-all '((if #f (car '()) 2)))))
(is (equal? '((zero other))
            (amb-all '((define (kind n) (if (= n 0) 'zero 'other))
                       (list (kind 0) (kind 3))))))
(is (equal? '(120) (amb-all '((define (fact n) (if (= n 0) 1 (* n (fact (- n 1)))))
                              (fact 5)))))
```

## Exercise: amb

Define `(amb-analyze-amb exp)`. Analyze each choice of `(amb choice ...)`.
The execution procedure tries the first choice, with the original
`succeed`. Its failure procedure tries the next choice, and so on. When no
choice is left, call the original `fail`.

```stub
(define (amb-analyze-amb exp)
  (not-written-yet 'amb-analyze-amb))
```

```hint
Use a named `let` over the analyzed choices inside the execution
procedure: `(let try ([choices choices]) ...)`. With choices left, run
`((car choices) env succeed (lambda () (try (cdr choices))))`.
```

```solution
(define (amb-analyze-amb exp)
  (let ([choices (map amb-analyze (cdr exp))])
    (lambda (env succeed fail)
      (let try ([choices choices])
        (if (null? choices)
            (fail)
            ((car choices) env succeed (lambda () (try (cdr choices)))))))))
```

```check
(is (equal? '(1 2 3) (amb-all '((amb 1 2 3)))))
(is (equal? '() (amb-all '((amb)))))
(is (equal? '((1 a) (1 b) (2 a) (2 b)) (amb-all '((list (amb 1 2) (amb 'a 'b))))))
(is (equal? '(2 4 6) (amb-all (append amb-prelude
                                      '((define n (amb 1 2 3 4 5 6))
                                        (require (even? n))
                                        n)))))
(is (equal? '((3 7) (7 3))
            (amb-all (append amb-prelude
                             '((define (upto lo hi) (require (<= lo hi)) (amb lo (upto (+ lo 1) hi)))
                               (define a (upto 1 9))
                               (define b (upto 1 9))
                               (require (= (+ a b) 10))
                               (require (= (* a b) 21))
                               (list a b))))))
```

## Exercise: set!

Define `(amb-analyze-set! exp)`, for `(set! name value)`. An assignment
must be undone when the search goes back past it, or a later choice sees a
value left over from an abandoned one.

Run the value's execution procedure. On success, save the old value of
`name`, assign the new one with `mc-assign!`, and succeed with `(void)`.
The failure procedure you pass on puts the old value back, then calls the
failure procedure the value came with.

```stub
(define (amb-analyze-set! exp)
  (not-written-yet 'amb-analyze-set!))
```

```hint
Inside the success procedure `(lambda (new fail2) ...)`, get the old value
with `mc-lookup`. Succeed with
`(lambda () (mc-assign! name old env) (fail2))` as the failure procedure.
```

```solution
(define (amb-analyze-set! exp)
  (let ([name (cadr exp)]
        [value (amb-analyze (caddr exp))])
    (lambda (env succeed fail)
      (value env
             (lambda (new fail2)
               (let ([old (mc-lookup name env)])
                 (mc-assign! name new env)
                 (succeed (void)
                          (lambda ()
                            (mc-assign! name old env)
                            (fail2)))))
             fail))))
```

```check
(is (equal? '(5 6) (amb-all '((define y 0) (set! y (amb 5 6)) y))))
(is (equal? '(1 1 1) (amb-all '((define count 0)
                                (define x (amb 'a 'b 'c))
                                (set! count (+ count 1))
                                count))))
(is (equal? '((a 1) (b 1)) (amb-all '((define count 0)
                                      (define x (amb 'a 'b))
                                      (set! count (+ count 1))
                                      (list x count)))))
```

## Exercise: A puzzle

Define `(amb-pet-puzzle)`. It returns a program, as a list of expressions,
that solves this puzzle by search with `amb` and `require`:

Ava, Ben and Cy each own one pet, and no two own the same kind. The pets
are a cat, a dog and a fish.

- Ava does not own the dog.
- Ben does not own the cat.
- Cy owns neither the fish nor the cat.

The program's last expression is the list
`((ava pet) (ben pet) (cy pet))`, with each pet a symbol. The checks run it
after `amb-prelude`, so `require` and `distinct?` are there to use.

```stub
(define (amb-pet-puzzle)
  (not-written-yet 'amb-pet-puzzle))
```

```hint
Define each owner's pet as `(amb 'cat 'dog 'fish)`. Require that the three
are `distinct?`, then write one `require` per fact, with `eq?` and `not`.
```

```solution
(define (amb-pet-puzzle)
  '((define ava (amb 'cat 'dog 'fish))
    (define ben (amb 'cat 'dog 'fish))
    (define cy (amb 'cat 'dog 'fish))
    (require (distinct? (list ava ben cy)))
    (require (not (eq? ava 'dog)))
    (require (not (eq? ben 'cat)))
    (require (not (eq? cy 'fish)))
    (require (not (eq? cy 'cat)))
    (list (list 'ava ava) (list 'ben ben) (list 'cy cy))))
```

```check
(is (equal? '(((ava cat) (ben fish) (cy dog)))
            (amb-all (append amb-prelude (amb-pet-puzzle)))))
```
