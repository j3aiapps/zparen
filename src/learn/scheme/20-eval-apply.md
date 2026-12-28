---
title: Eval and apply
level: master
reading: SICP, sections 4.1.1, 4.1.3 and 4.1.4
project: Evaluator
---
The Master level builds one program over five lessons: an **evaluator**, a
Scheme program that runs Scheme programs. An evaluator written in the
language it evaluates is called **metacircular**. It is short, because Chez
does the hard parts, such as numbers and memory. What is left shows exactly
what each part of the language means.

Your evaluator takes a program as data, a quoted list:
`(mc-eval '(* 2 3) env)` returns 6. Its names start with `mc-` because Chez
already has `eval`, `apply` and `environment`.

### Programs are lists

The evaluator never reads text. The Scheme reader has already turned the
program into lists and symbols, so the evaluator takes it apart with `car`
and `cdr`, as it would any other list.

```scheme
(let ([exp '(if (> x 0) x (- x))])
  (list (car exp) (cadr exp) (caddr exp) (cadddr exp)))
```

To build an expression, write it with a backquote, a **quasiquote**. It
quotes like `'`, except where a comma asks for a value. `,@` puts in the
elements of a list, one by one.

```scheme
(let ([params '(x y)] [body '((display x) (+ x y))])
  `(lambda ,params ,@body))
```

### The provided code

This project starts with code written for you, at the top of the lesson's
file. Open **Provided code** below to read it. It holds the bookkeeping:
environments, the two kinds of procedure, a table of special forms, and a
driver. The exercises write the ideas.

```given
;;; Expressions that are their own value.
(define (mc-self-evaluating? exp)
  (or (number? exp) (string? exp) (char? exp) (boolean? exp)))

;;; Procedures. A primitive wraps a Chez procedure. A closure is a
;;; compound procedure: its parameters, its body (a list of
;;; expressions), and the environment its lambda was evaluated in.
(define-record-type mc-primitive (fields name proc))
(define-record-type mc-closure (fields params body env))

;;; An environment is a list of frames, the innermost first. A frame
;;; holds an association list of bindings, each a pair (name . value).
(define-record-type mc-frame (fields (mutable bindings)))

;; Chez prints a record with all its fields. A closure's environment
;; can hold the closure itself, so these print a short tag instead.
(record-writer (record-type-descriptor mc-closure)
  (lambda (r port wr) (display "#<compound procedure>" port)))
(record-writer (record-type-descriptor mc-primitive)
  (lambda (r port wr) (display "#<primitive " port) (wr (mc-primitive-name r) port) (display ">" port)))
(record-writer (record-type-descriptor mc-frame)
  (lambda (r port wr) (display "#<frame " port) (wr (map car (mc-frame-bindings r)) port) (display ">" port)))

;; The bindings of PARAMS to ARGS. PARAMS is a list of names, one name
;; that takes all the arguments as a list, or a dotted list of both.
(define (mc-bind-params params args)
  (cond [(symbol? params) (list (cons params args))]
        [(null? params)
         (if (null? args) '() (error 'mc-apply "too many arguments" args))]
        [(null? args) (error 'mc-apply "too few arguments" params)]
        [else (cons (cons (car params) (car args))
                    (mc-bind-params (cdr params) (cdr args)))]))

;; ENV with a new frame in front, which binds PARAMS to ARGS.
(define (mc-extend-env params args env)
  (cons (make-mc-frame (mc-bind-params params args)) env))

;; The binding of NAME in the nearest frame that has one, or #f.
(define (mc-find-binding name env)
  (and (pair? env)
       (or (assq name (mc-frame-bindings (car env)))
           (mc-find-binding name (cdr env)))))

;; The value of NAME. A variable whose value is the symbol *unassigned*
;; exists but has no value yet: lesson 21 uses that.
(define (mc-lookup name env)
  (let ([binding (mc-find-binding name env)])
    (cond [(not binding) (error 'mc-lookup "unbound variable" name)]
          [(eq? (cdr binding) '*unassigned*)
           (error 'mc-lookup "variable has no value yet" name)]
          [else (cdr binding)])))

;; Binds NAME to VALUE in the first frame of ENV.
(define (mc-define! name value env)
  (let* ([frame (car env)]
         [binding (assq name (mc-frame-bindings frame))])
    (if binding
        (set-cdr! binding value)
        (mc-frame-bindings-set! frame (cons (cons name value) (mc-frame-bindings frame))))))

;; Changes the nearest binding of NAME to VALUE.
(define (mc-assign! name value env)
  (let ([binding (mc-find-binding name env)])
    (if binding
        (set-cdr! binding value)
        (error 'mc-assign! "unbound variable" name))))

;;; The primitives, and a new global environment that holds them.
(define mc-primitive-procedures
  (list (cons '+ +) (cons '- -) (cons '* *) (cons '/ /)
        (cons '= =) (cons '< <) (cons '> >) (cons '<= <=) (cons '>= >=)
        (cons 'abs abs) (cons 'remainder remainder)
        (cons 'even? even?) (cons 'odd? odd?) (cons 'zero? zero?)
        (cons 'not not) (cons 'eq? eq?) (cons 'eqv? eqv?) (cons 'equal? equal?)
        (cons 'number? number?) (cons 'symbol? symbol?)
        (cons 'null? null?) (cons 'pair? pair?)
        (cons 'cons cons) (cons 'car car) (cons 'cdr cdr) (cons 'cadr cadr)
        (cons 'list list) (cons 'length length) (cons 'append append)
        (cons 'member member) (cons 'display display) (cons 'newline newline)))

(define (make-global-env)
  (mc-extend-env (map car mc-primitive-procedures)
                 (map (lambda (p) (make-mc-primitive (car p) (cdr p)))
                      mc-primitive-procedures)
                 '()))

;;; Special forms: a table from each keyword to its handler, a
;;; procedure of the expression and the environment.
(define mc-special-forms (make-eq-hashtable))

(define (mc-special-form! keyword handler)
  (hashtable-set! mc-special-forms keyword handler))

;; The handler for KEYWORD, or #f when KEYWORD names no special form.
(define (mc-special-form keyword)
  (and (symbol? keyword) (hashtable-ref mc-special-forms keyword #f)))

;; Evaluates the expressions of EXPS in order. Answers the last value.
(define (mc-eval-sequence exps env)
  (if (null? (cdr exps))
      (mc-eval (car exps) env)
      (begin (mc-eval (car exps) env)
             (mc-eval-sequence (cdr exps) env))))

(mc-special-form! 'quote (lambda (exp env) (cadr exp)))
(mc-special-form! 'begin (lambda (exp env) (mc-eval-sequence (cdr exp) env)))
(mc-special-form! 'lambda
  (lambda (exp env) (make-mc-closure (cadr exp) (cddr exp) env)))
(mc-special-form! 'set!
  (lambda (exp env) (mc-assign! (cadr exp) (mc-eval (caddr exp) env) env)))

;; The exercises write these two handlers. Each entry calls the handler
;; by name, so the table always uses its newest definition.
(mc-special-form! 'if (lambda (exp env) (mc-eval-if exp env)))
(mc-special-form! 'define (lambda (exp env) (mc-eval-define exp env)))

;; Derived forms. Each one evaluates its translation into the forms
;; above. Lesson 21 writes the translations.
(mc-special-form! 'let (lambda (exp env) (mc-eval (mc-let->combination exp) env)))
(mc-special-form! 'cond (lambda (exp env) (mc-eval (mc-cond->if exp) env)))
(mc-special-form! 'and (lambda (exp env) (mc-eval (mc-and->if exp) env)))
(mc-special-form! 'or (lambda (exp env) (mc-eval (mc-or->if exp) env)))

;;; Runs a program, a list of expressions, in a new global environment.
;;; Answers the value of the last expression.
(define (mc-run exps)
  (mc-eval-sequence exps (make-global-env)))
```

### Environments

An **environment** says what each name means. Here it is a list of frames.
A frame holds bindings, each a name and its value. To look a name up, the
evaluator searches the first frame, then the next, and so on.
`mc-extend-env` puts a new frame in front, which is what a procedure call
does. `make-global-env` makes a new environment of one frame, with the
primitives such as `+` and `car`.

```scheme
(let* ([global (make-global-env)]
       [inner (mc-extend-env '(x y) '(1 2) global)])
  (mc-define! 'z 3 inner)
  (list (mc-lookup 'y inner) (mc-lookup 'z inner) (mc-lookup '+ inner)))
```

A binding in an inner frame hides one of the same name further out.
`mc-define!` always binds in the first frame. `mc-assign!` changes the
nearest binding, which is what `set!` does.

```scheme
(let* ([outer (mc-extend-env '(x) '(1) (make-global-env))]
       [inner (mc-extend-env '(x) '(2) outer)])
  (mc-assign! 'x 20 inner)
  (list (mc-lookup 'x inner) (mc-lookup 'x outer)))
```

### Two kinds of procedure

A **primitive** wraps a Chez procedure, such as `+`. A **compound**
procedure is one the program made with `lambda`. It is a record of three
parts: the parameters, the body, and the environment where the `lambda`
was evaluated. That third part makes closures work. The body runs in a new
frame on top of the environment of the definition, not the environment of
the call.

```scheme
(let ([square (make-mc-closure '(n) '((* n n)) (make-global-env))])
  (list (mc-closure? square) (mc-closure-params square) (mc-closure-body square)))
```

### Special forms in a table

Most expressions are procedure calls. A few, such as `if` and `define`, are
**special forms**. Each has its own rule, and does not evaluate all its
parts. The evaluator keeps a table from each keyword to a **handler**, a
procedure of the expression and the environment. To evaluate an `if`, it
calls the handler for `if`. This style is **data-directed**: to add a form,
you add a table entry, and `mc-eval` does not change. The table already
has entries for `let`, `cond`, `and` and `or`. The next lesson writes the
code they call.

```scheme
(let ([handler (mc-special-form 'quote)])
  (list (handler '(quote (a b)) (make-global-env))
        (mc-special-form 'launch)))
```

### Eval and apply

Two procedures do the work. `mc-eval` takes an expression and an
environment, and finds the value. `mc-apply` takes a procedure and a list
of argument values, and runs the procedure. Each calls the other. To
evaluate a call, `mc-eval` evaluates the operator and the operands, then
passes them to `mc-apply`. To run a compound procedure, `mc-apply`
evaluates its body with `mc-eval`.

Here is the same cycle for a calculator that knows only `+` and `*`. It has
one case for numbers, and one for calls, which evaluates the parts first.

```scheme
(letrec ([calc (lambda (exp)
                 (if (number? exp)
                     exp
                     (apply (if (eq? (car exp) '+) + *)
                            (map calc (cdr exp)))))])
  (calc '(+ 1 (* 2 3) 4)))
```

## Exercise: Eval

Define `(mc-eval exp env)`, which returns the value of the expression `exp`
in the environment `env`:

- A number, string, character or boolean is its own value.
  `mc-self-evaluating?` tests for one.
- A symbol is a variable. Look it up with `mc-lookup`.
- A pair whose first element names a special form goes to that form's
  handler: `((mc-special-form (car exp)) exp env)`.
- Any other pair is a call. Evaluate the operator and each operand in
  `env`, then pass the procedure and the list of values to `mc-apply`. You
  write `mc-apply` in the next exercise.
- Anything else is an error: `(error 'mc-eval "unknown expression" exp)`.

The checks use the first three cases only, with `quote` and `begin`, whose
handlers are provided.

```stub
(define (mc-eval exp env)
  (not-written-yet 'mc-eval))
```

```hint
Use `cond`, one clause per case, in the order above. `mc-special-form`
returns `#f` for a name that is not a special form, so the clause
`[(and (pair? exp) (mc-special-form (car exp))) ...]` can come before the
clause for calls. For a call, `(map (lambda (e) (mc-eval e env)) (cdr exp))`
evaluates the operands.
```

```solution
(define (mc-eval exp env)
  (cond [(mc-self-evaluating? exp) exp]
        [(symbol? exp) (mc-lookup exp env)]
        [(and (pair? exp) (mc-special-form (car exp)))
         ((mc-special-form (car exp)) exp env)]
        [(pair? exp)
         (mc-apply (mc-eval (car exp) env)
                   (map (lambda (e) (mc-eval e env)) (cdr exp)))]
        [else (error 'mc-eval "unknown expression" exp)]))
```

```check
(let ([env (mc-extend-env '(x y) '(5 hello) (make-global-env))])
  (is (equal? 42 (mc-eval 42 env)))
  (is (equal? "hi" (mc-eval "hi" env)))
  (is (eq? #t (mc-eval #t env)))
  (is (equal? 5 (mc-eval 'x env)))
  (is (eq? 'hello (mc-eval 'y env)))
  (is (mc-primitive? (mc-eval 'car env)))
  (is (equal? '(a b) (mc-eval '(quote (a b)) env)))
  (is (equal? 3 (mc-eval '(begin 1 2 3) env)))
  (signals (mc-eval 'nowhere env)))
```

## Exercise: Apply

Define `(mc-apply proc args)`, which runs the procedure `proc` on the list
of argument values `args`:

- A primitive runs its Chez procedure, `(mc-primitive-proc proc)`, on the
  arguments. Chez's own `apply` does that.
- A compound procedure evaluates its body in a new environment. The new
  environment extends the closure's own environment with a frame that binds
  the parameters to the arguments. Evaluate the body with
  `mc-eval-sequence`, which returns the value of its last expression.
- Anything else is an error: `(error 'mc-apply "not a procedure" proc)`.

`mc-extend-env` checks the number of arguments. It also takes a single name
as the parameters, so `(lambda args args)` works too.

```stub
(define (mc-apply proc args)
  (not-written-yet 'mc-apply))
```

```hint
Use the closure's environment, `(mc-closure-env proc)`, not the caller's.
`mc-apply` has no caller's environment to use, and that is on purpose.
```

```solution
(define (mc-apply proc args)
  (cond [(mc-primitive? proc) (apply (mc-primitive-proc proc) args)]
        [(mc-closure? proc)
         (mc-eval-sequence (mc-closure-body proc)
                           (mc-extend-env (mc-closure-params proc) args
                                          (mc-closure-env proc)))]
        [else (error 'mc-apply "not a procedure" proc)]))
```

```check
(let ([env (make-global-env)])
  (is (equal? 7 (mc-apply (mc-lookup '+ env) '(3 4))))
  (is (equal? 49 (mc-apply (make-mc-closure '(n) '((* n n)) env) '(7))))
  (is (equal? 11 (mc-eval '(+ 1 (* 2 5)) env)))
  (is (equal? 6 (mc-eval '((lambda (x) (* x 2)) 3) env)))
  (is (equal? '(1 2 3) (mc-eval '((lambda args args) 1 2 3) env)))
  (is (equal? 15 (mc-eval '(((lambda (a) (lambda (b) (+ a b))) 10) 5) env)))
  (signals (mc-eval '(5 6) env))
  (signals (mc-eval '((lambda (x) x)) env)))
```

## Exercise: If

Define `(mc-eval-if exp env)`, the handler for `(if test then else)`. The
provided code puts it in the table. Evaluate `test`. If its value is
anything but `#f`, evaluate `then` and return its value. If not, evaluate
`else` and return its value. The `else` part is optional: when it is
missing and the test is false, return `(void)`, as Chez does.

Evaluate only the branch you need. Your `if` can use Scheme's `if` to
choose, so it gets Scheme's rule for what counts as true. That is the
metacircular part.

```stub
(define (mc-eval-if exp env)
  (not-written-yet 'mc-eval-if))
```

```hint
The parts are `(cadr exp)`, `(caddr exp)` and, when `(cdddr exp)` is not
empty, `(cadddr exp)`.
```

```solution
(define (mc-eval-if exp env)
  (cond [(mc-eval (cadr exp) env) (mc-eval (caddr exp) env)]
        [(null? (cdddr exp)) (void)]
        [else (mc-eval (cadddr exp) env)]))
```

```check
(let ([env (make-global-env)])
  (is (eq? 'yes (mc-eval '(if (< 1 2) 'yes 'no) env)))
  (is (eq? 'no (mc-eval '(if (= 1 2) 'yes 'no) env)))
  (is (eq? 'yes (mc-eval '(if 0 'yes 'no) env)))
  (is (eq? 'yes (mc-eval '(if '() 'yes 'no) env)))
  (is (equal? 1 (mc-eval '(if #t 1 (car '())) env)))
  (is (equal? 2 (mc-eval '(if #f (car '()) 2) env)))
  (is (eq? (void) (mc-eval '(if #f 1) env))))
```

## Exercise: Define

Define `(mc-eval-define exp env)`, the handler for both shapes of `define`.
It binds the name in the first frame of `env` with `mc-define!`, and
returns the name.

- `(define name value)` evaluates `value` in `env`.
- `(define (name param ...) body ...)` is short for
  `(define name (lambda (param ...) body ...))`. Build that `lambda`
  expression as a list and evaluate it with `mc-eval`. Then the `lambda`
  handler makes every compound procedure, and the next lesson relies on
  that.

The checks run whole programs with `mc-run`, from the provided code. It
evaluates a list of expressions in a new global environment and returns
the value of the last one.

```stub
(define (mc-eval-define exp env)
  (not-written-yet 'mc-eval-define))
```

```hint
For `(define (f x y) body ...)`, the target `(cadr exp)` is the pair
`(f x y)`. The name is its `car`, the parameters its `cdr`, and the body is
`(cddr exp)`. The quasiquote `` `(lambda ,params ,@body) `` builds the
`lambda` expression.
```

```solution
(define (mc-eval-define exp env)
  (let ([target (cadr exp)])
    (if (pair? target)
        (let ([name (car target)])
          (mc-define! name (mc-eval `(lambda ,(cdr target) ,@(cddr exp)) env) env)
          name)
        (begin (mc-define! target (mc-eval (caddr exp) env) env)
               target))))
```

```check
(is (eq? 'size (mc-eval '(define size 10) (make-global-env))))
(is (equal? 20 (mc-run '((define size 10) (* size 2)))))
(is (equal? 120 (mc-run '((define (fact n) (if (= n 0) 1 (* n (fact (- n 1)))))
                          (fact 5)))))
(is (equal? 18 (mc-run '((define (twice f x) (f (f x)))
                         (twice (lambda (y) (* y 3)) 2)))))
(is (equal? 3 (mc-run '((define (make-counter)
                          (define n 0)
                          (lambda () (set! n (+ n 1)) n))
                        (define tick (make-counter))
                        (tick) (tick) (tick)))))
(is (equal? '(1 2) (mc-run '((define (f) (define a 1) (define b 2) (list a b))
                             (f)))))
```
