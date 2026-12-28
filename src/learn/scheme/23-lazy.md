---
title: A lazy evaluator
level: master
reading: SICP, sections 4.2.1–4.2.3
project: Evaluator
---
Scheme evaluates every argument before it calls a procedure. That order is
**applicative order**. The other choice is **normal order**: pass the
arguments unevaluated, and evaluate each one only when its value is needed.
A language that does that is **lazy**. This lesson changes one rule of your
evaluator to make it lazy, and gets lazy lists for free. The new names
start with `lazy-`.

### Why wait

A procedure may not use every argument. Under applicative order, an
argument that fails, or never finishes, breaks the call anyway. Scheme's
`delay` and `force`, from the lesson on streams, let you wait by hand:

```scheme
(let ([pick (lambda (n other) (if (= n 0) 'zero (force other)))])
  (pick 0 (delay (/ 1 0))))
```

A lazy evaluator does that for every argument of every compound procedure,
with no `delay` in the program.

### Thunks

The lazy evaluator wraps each argument in a **thunk**: a record of the
argument's expression and the environment of the call. To **force** a thunk
is to evaluate its expression in its environment. A thunk remembers its
value after the first time, so it is evaluated at most once. That is a
**memoized** thunk.

```given
;;; A thunk: an expression to evaluate later in an environment. Once it
;;; is forced, VALUE holds the result, EVALUATED is #t, and EXP and ENV
;;; are cleared, so the environment can be reclaimed.
(define-record-type lazy-thunk
  (fields (mutable exp) (mutable env) (mutable value) (mutable evaluated)))

(record-writer (record-type-descriptor lazy-thunk)
  (lambda (r port wr)
    (if (lazy-thunk-evaluated r)
        (begin (display "#<thunk, forced: " port) (wr (lazy-thunk-value r) port))
        (begin (display "#<thunk " port) (wr (lazy-thunk-exp r) port)))
    (display ">" port)))

;; A thunk to evaluate EXP in ENV later.
(define (lazy-delay exp env)
  (make-lazy-thunk exp env #f #f))

;; The real value of EXP in ENV: a value, never a thunk.
(define (lazy-actual-value exp env)
  (lazy-force (lazy-eval exp env)))

;;; The lazy evaluator's table of special forms, as in lesson 20.
(define lazy-special-forms (make-eq-hashtable))

(define (lazy-special-form! keyword handler)
  (hashtable-set! lazy-special-forms keyword handler))

;;; The lazy evaluator. It is mc-eval with one change: a call passes the
;;; operand expressions, not their values, to lazy-apply.
(define (lazy-eval exp env)
  (cond [(mc-self-evaluating? exp) exp]
        [(symbol? exp) (mc-lookup exp env)]
        [(and (pair? exp) (symbol? (car exp))
              (hashtable-ref lazy-special-forms (car exp) #f))
         ((hashtable-ref lazy-special-forms (car exp) #f) exp env)]
        [(pair? exp)
         (lazy-apply (lazy-actual-value (car exp) env) (cdr exp) env)]
        [else (error 'lazy-eval "unknown expression" exp)]))

(define (lazy-eval-sequence exps env)
  (if (null? (cdr exps))
      (lazy-eval (car exps) env)
      (begin (lazy-eval (car exps) env)
             (lazy-eval-sequence (cdr exps) env))))

;;; Runs a program in a new global environment. Answers the real value
;;; of its last expression.
(define (lazy-run exps)
  (lazy-force (lazy-eval-sequence exps (make-global-env))))

;; Compound procedures are lesson 20's mc-closure records.
(lazy-special-form! 'quote (lambda (exp env) (cadr exp)))
(lazy-special-form! 'lambda
  (lambda (exp env) (make-mc-closure (cadr exp) (cddr exp) env)))
(lazy-special-form! 'begin (lambda (exp env) (lazy-eval-sequence (cdr exp) env)))
(lazy-special-form! 'define
  (lambda (exp env)
    (mc-define! (mc-definition-name exp) (lazy-eval (mc-definition-value exp) env) env)
    (mc-definition-name exp)))
(lazy-special-form! 'set!
  (lambda (exp env) (mc-assign! (cadr exp) (lazy-eval (caddr exp) env) env)))
(lazy-special-form! 'if (lambda (exp env) (lazy-eval-if exp env)))

;; Derived forms: evaluate the translation from lesson 21.
(lazy-special-form! 'let (lambda (exp env) (lazy-eval (mc-let->combination exp) env)))
(lazy-special-form! 'cond (lambda (exp env) (lazy-eval (mc-cond->if exp) env)))
(lazy-special-form! 'and (lambda (exp env) (lazy-eval (mc-and->if exp) env)))
(lazy-special-form! 'or (lambda (exp env) (lazy-eval (mc-or->if exp) env)))
```

A new thunk holds its expression and waits:

```scheme
(lazy-delay '(+ 1 2) (make-global-env))
```

### Where values are needed

A thunk can travel a long way: into a variable, out of a procedure, into
another call. Something must force it at last. The evaluator forces a value
at four places, where it cannot go on without it:

- The operator of a call, since the evaluator must know which procedure to
  run. The provided `lazy-eval` uses `lazy-actual-value` for it.
- The arguments of a primitive. Chez's `+` cannot add thunks.
- The test of an `if`, since it chooses the branch.
- The final value of the program, in `lazy-run`.

Everywhere else, the evaluator passes the thunk along as it is. A variable
can hold a thunk, and evaluating the variable returns the thunk. Forcing
must therefore keep going until the result is not a thunk.

```scheme
(let ([t (lazy-delay ''ready (make-global-env))])
  (list (lazy-thunk? t) (lazy-thunk-evaluated t)))
```

### Lazy lists

With lazy arguments, a pair needs no special form. Define `cons` as a
procedure that returns a procedure, and its two parts stay thunks until
something takes them out. A list can then be infinite: only the part you
look at is ever made. Scheme's own closures can show the shape, with
explicit thunks:

```scheme
(let* ([pair (lambda (a d) (lambda (m) (m a d)))]
       [head (lambda (p) (p (lambda (a d) (a))))]
       [p (pair (lambda () 1) (lambda () (/ 1 0)))])
  (head p))
```

## Exercise: Force

Define `(lazy-force obj)`. A value that is not a thunk is its own result.
For a thunk:

- If it was forced before, return its saved value.
- If not, find the real value of its expression in its environment with
  `lazy-actual-value`, which forces again whatever comes back. Save the
  value in the thunk, mark it evaluated, and clear its expression and
  environment to `#f`. Return the value.

```stub
(define (lazy-force obj)
  (not-written-yet 'lazy-force))
```

```hint
The record has the mutators `lazy-thunk-value-set!`,
`lazy-thunk-evaluated-set!`, `lazy-thunk-exp-set!` and
`lazy-thunk-env-set!`.
```

```solution
(define (lazy-force obj)
  (cond [(not (lazy-thunk? obj)) obj]
        [(lazy-thunk-evaluated obj) (lazy-thunk-value obj)]
        [else
         (let ([value (lazy-actual-value (lazy-thunk-exp obj) (lazy-thunk-env obj))])
           (lazy-thunk-value-set! obj value)
           (lazy-thunk-evaluated-set! obj #t)
           (lazy-thunk-exp-set! obj #f)
           (lazy-thunk-env-set! obj #f)
           value)]))
```

```check
(is (equal? 5 (lazy-force 5)))
(let* ([env (mc-extend-env '(x) '(1) (make-global-env))]
       [t (lazy-delay 'x env)])
  (is (equal? 1 (lazy-force t)))
  (is (lazy-thunk-evaluated t))
  (is (eq? #f (lazy-thunk-env t)))
  (mc-assign! 'x 2 env)
  (is (equal? 1 (lazy-force t)))
  (is (equal? 2 (lazy-force (lazy-delay 'x env)))))
(let* ([inner (mc-extend-env '(x) '(hello) (make-global-env))]
       [outer (mc-extend-env '(y) (list (lazy-delay 'x inner)) (make-global-env))])
  (is (eq? 'hello (lazy-force (lazy-delay 'y outer)))))
```

## Exercise: Apply, lazily

Define `(lazy-apply proc operands env)`. `operands` is the list of operand
expressions, not yet evaluated, and `env` is the environment of the call.

- A primitive needs real values. Find each one with `lazy-actual-value`,
  then run the Chez procedure on them.
- A compound procedure, an `mc-closure`, gets a thunk for each operand,
  made with `lazy-delay` in `env`. Bind the parameters to the thunks in a
  frame on top of the closure's environment, and evaluate the body with
  `lazy-eval-sequence`.
- Anything else is an error: `(error 'lazy-apply "not a procedure" proc)`.

```stub
(define (lazy-apply proc operands env)
  (not-written-yet 'lazy-apply))
```

```hint
It is your `mc-apply`, with the operands evaluated here instead of in the
caller. Map `(lambda (e) (lazy-actual-value e env))` over the operands for
a primitive, and `(lambda (e) (lazy-delay e env))` for a closure.
```

```solution
(define (lazy-apply proc operands env)
  (cond [(mc-primitive? proc)
         (apply (mc-primitive-proc proc)
                (map (lambda (e) (lazy-actual-value e env)) operands))]
        [(mc-closure? proc)
         (lazy-eval-sequence
          (mc-closure-body proc)
          (mc-extend-env (mc-closure-params proc)
                         (map (lambda (e) (lazy-delay e env)) operands)
                         (mc-closure-env proc)))]
        [else (error 'lazy-apply "not a procedure" proc)]))
```

```check
(is (equal? 7 (lazy-run '((+ 3 4)))))
(is (equal? 1 (lazy-run '((define (try a b) (if (= a 0) 1 b))
                          (try 0 (/ 1 0))))))
(is (equal? 120 (lazy-run '((define (fact n) (if (= n 0) 1 (* n (fact (- n 1)))))
                            (fact 5)))))
(is (equal? '(10 1) (lazy-run '((define count 0)
                                (define (id x) (set! count (+ count 1)) x)
                                (define (twice x) (+ x x))
                                (define r (twice (id 5)))
                                (list r count)))))
(signals (lazy-run '((5 6))))
```

## Exercise: The lazy if

The provided code puts `lazy-eval-if` in the table for `if`. It has a bug.
A procedure that tests its parameter takes the wrong branch:
`(define (pick flag) (if flag 'yes 'no))` returns `yes` for
`(pick (= 1 2))`. Find the bug and fix it.

```fix
(define (lazy-eval-if exp env)
  (cond [(lazy-eval (cadr exp) env) (lazy-eval (caddr exp) env)]
        [(null? (cdddr exp)) (void)]
        [else (lazy-eval (cadddr exp) env)]))
```

```hint
Inside `pick`, `flag` is bound to a thunk. What does `lazy-eval` return for
a variable bound to a thunk, and is that value `#f`? Look again at the list
of places in **Where values are needed**.
```

```solution
(define (lazy-eval-if exp env)
  (cond [(lazy-actual-value (cadr exp) env) (lazy-eval (caddr exp) env)]
        [(null? (cdddr exp)) (void)]
        [else (lazy-eval (cadddr exp) env)]))
```

```check
(is (eq? 'no (lazy-run '((define (pick flag) (if flag 'yes 'no))
                         (pick (= 1 2))))))
(is (eq? 'yes (lazy-run '((define (pick flag) (if flag 'yes 'no))
                          (pick (= 1 1))))))
(is (equal? '(b a) (lazy-run '((define (pick flag x y) (if flag x y))
                               (list (pick #f 'a 'b) (pick #t 'a 'b))))))
```

## Exercise: Lazy lists

Define `(lazy-list-prelude)`. It returns a list of definitions, as data,
for programs of the lazy evaluator to start with:

- `(lcons a d)` makes a pair. Write it as a compound procedure, so both
  parts stay thunks.
- `(lcar p)` and `(lcdr p)` take the parts out.
- `(ltake n s)` returns the first `n` elements of the lazy list `s` as an
  ordinary list, made with the primitive `cons`. It ends at `'()` when `n`
  is 0.

The checks put the prelude in front of a program, so
`(define ones (lcons 1 ones))` makes an endless list of ones.

```stub
(define (lazy-list-prelude)
  (not-written-yet 'lazy-list-prelude))
```

```hint
Return a quoted list. A pair is a procedure that takes a selector and calls
it on both parts: `(define (lcons a d) (lambda (m) (m a d)))`. Then `lcar`
passes the selector `(lambda (a d) a)`.
```

```solution
(define (lazy-list-prelude)
  '((define (lcons a d) (lambda (m) (m a d)))
    (define (lcar p) (p (lambda (a d) a)))
    (define (lcdr p) (p (lambda (a d) d)))
    (define (ltake n s)
      (if (= n 0)
          '()
          (cons (lcar s) (ltake (- n 1) (lcdr s)))))))
```

```check
(is (equal? '(1 1 1) (lazy-run (append (lazy-list-prelude)
                                       '((define ones (lcons 1 ones))
                                         (ltake 3 ones))))))
(is (equal? '(0 1 2 3 4) (lazy-run (append (lazy-list-prelude)
                                           '((define (from n) (lcons n (from (+ n 1))))
                                             (ltake 5 (from 0)))))))
(is (equal? 7 (lazy-run (append (lazy-list-prelude)
                                '((lcar (lcons 7 (car '()))))))))
(is (equal? '(1 2 3 5 8) (lazy-run (append (lazy-list-prelude)
                                           '((define (add-lists a b)
                                               (lcons (+ (lcar a) (lcar b))
                                                      (add-lists (lcdr a) (lcdr b))))
                                             (define fibs (lcons 1 (lcons 2 (add-lists fibs (lcdr fibs)))))
                                             (ltake 5 fibs))))))
```
