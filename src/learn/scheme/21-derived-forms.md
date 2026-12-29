---
title: Derived forms
level: master
reading: SICP, sections 4.1.2 and 4.1.6, and exercise 4.3
project: Evaluator
---
Your evaluator knows six special forms: `quote`, `if`, `lambda`, `define`,
`set!` and `begin`. Scheme has many more, but most of them are shorthand.
A `let` means a `lambda` called at once. A `cond` means a chain of `if`
expressions. Such a form is a **derived form**: the evaluator translates it
into core forms, then evaluates the translation. This lesson adds `let`,
`cond`, `and` and `or` that way, and makes internal definitions behave.

### Syntax procedures

A handler that writes `(caddr exp)` must know where each part of a form
sits. Small procedures with names, such as `mc-let-names`, hide that. The
code that uses them reads like a description of the form, and a change of
syntax changes one procedure. These are the **syntax procedures** for this
lesson:

```given
;;; Syntax procedures for let: (let ([name value] ...) body ...)
(define (mc-let-names exp) (map car (cadr exp)))
(define (mc-let-values exp) (map cadr (cadr exp)))
(define (mc-let-body exp) (cddr exp))

;;; Syntax procedures for cond: (cond [test body ...] ... [else body ...])
(define (mc-cond-clauses exp) (cdr exp))
(define (mc-else-clause? clause) (eq? (car clause) 'else))

;; One expression for the list EXPS: the expression itself when it is
;; alone, else a begin of them all.
(define (mc-sequence->exp exps)
  (if (null? (cdr exps)) (car exps) (cons 'begin exps)))

;;; Syntax procedures for define, in either shape. The value of
;;; (define (f x) body ...) is the expression (lambda (x) body ...).
(define (mc-definition? exp) (and (pair? exp) (eq? (car exp) 'define)))
(define (mc-definition-name exp)
  (if (pair? (cadr exp)) (car (cadr exp)) (cadr exp)))
(define (mc-definition-value exp)
  (if (pair? (cadr exp))
      `(lambda ,(cdr (cadr exp)) ,@(cddr exp))
      (caddr exp)))
```

```scheme
(let ([exp '(let ([a 1] [b 2]) (display a) (+ a b))])
  (list (mc-let-names exp) (mc-let-values exp) (mc-let-body exp)))
```

### One table entry per form

The table of special forms pays off here. Lesson 20's provided code has an
entry for each of `let`, `cond`, `and` and `or`. Each entry calls a
translation, which you write in this lesson, and evaluates the result. To
add a form, you add one entry and one translation. `mc-eval` stays as you
wrote it.

```scheme
(map (lambda (k) (procedure? (mc-special-form k))) '(let cond and or))
```

### Translation

A translation is a procedure from a list to a list. It runs nothing. It
only rearranges the parts of the form into an expression the evaluator
already knows. Scheme's own `let` works the same way:

```scheme
(list (let ([a 1] [b 2]) (+ a b))
      ((lambda (a b) (+ a b)) 1 2))
```

The quasiquote from lesson 20 builds the new expression. Here is one level
of a `cond` with two clauses:

```scheme
(let ([test '(> x 0)] [then ''pos] [rest ''other])
  `(if ,test ,then ,rest))
```

### Capture

A translation can bring in names of its own. If one of them is also a
name in the user's code, the user's name is **captured**, and the program
means something else. Say `(or a b)` became
`(let ([t a]) (if t t b))`. Then `(or #f t)` would return `#f`, because the
`t` in the last part would mean the translation's `t`. The `syntax-rules`
macros of earlier lessons avoid capture for you. A translation like this
one must avoid it by itself.

One way is to keep the user's code out of the new names' scope. Pass the
rest of the `or` as a procedure of no arguments, made outside the new
`lambda`:

```scheme
(let ([t 5])
  ((lambda (v k) (if v v (k))) #f (lambda () t)))
```

### Internal definitions

The definitions at the start of a body should all be in scope at once, so
that two inner procedures can call each other. Your evaluator binds an
inner `define` when it runs, one at a time, in the call's frame. That works
for most programs, but a definition that uses a later one can see the
wrong binding: an outer one of the same name. The cure is to **scan out**
the definitions before the body runs. Make every name first, with no value
yet, then assign the values in order. The provided `mc-lookup` reports a
name whose value is still the symbol `*unassigned*`. The evaluators of the
next lessons scan out every `lambda` body this way.

```scheme
(let ()
  (define (ev? n) (if (= n 0) #t (od? (- n 1))))
  (define (od? n) (if (= n 0) #f (ev? (- n 1))))
  (list (ev? 10) (od? 7)))
```

## Exercise: let

Define `(mc-let->combination exp)`. It translates
`(let ([name value] ...) body ...)` into
`((lambda (name ...) body ...) value ...)`. Use the syntax procedures.

```stub
(define (mc-let->combination exp)
  (not-written-yet 'mc-let->combination))
```

```hint
`` `((lambda ,(mc-let-names exp) ,@(mc-let-body exp)) ,@(mc-let-values exp)) ``
builds it in one expression.
```

```solution
(define (mc-let->combination exp)
  `((lambda ,(mc-let-names exp) ,@(mc-let-body exp)) ,@(mc-let-values exp)))
```

```check
(is (equal? '((lambda (x y) (+ x y)) 1 2)
            (mc-let->combination '(let ([x 1] [y 2]) (+ x y)))))
(is (equal? '((lambda () 5)) (mc-let->combination '(let () 5))))
(is (equal? '((lambda (x) (set! x 2) x) 1)
            (mc-let->combination '(let ([x 1]) (set! x 2) x))))
(is (equal? 30 (mc-run '((define x 10) (let ([x 20] [y x]) (+ x y))))))
(is (equal? '(2 1) (mc-run '((let ([a 1] [b 2]) (let ([a b] [b a]) (list a b)))))))
```

## Exercise: cond

Define `(mc-cond->if exp)`. It translates a `cond` into nested `if`
expressions. Each clause `[test body ...]` becomes
`(if test body-expression rest)`, where `rest` is the translation of the
clauses after it. Make the body one expression with `mc-sequence->exp`.
An `else` clause becomes just its body expression. With no clauses left,
the translation is `#f`.

Every clause here has at least one body expression, and `=>` is not
supported.

```stub
(define (mc-cond->if exp)
  (not-written-yet 'mc-cond->if))
```

```hint
Write a local recursive procedure over the list of clauses, with a named
`let`. A clause's test is its `car`, and its body is its `cdr`.
```

```solution
(define (mc-cond->if exp)
  (let expand ([clauses (mc-cond-clauses exp)])
    (cond [(null? clauses) #f]
          [(mc-else-clause? (car clauses)) (mc-sequence->exp (cdar clauses))]
          [else `(if ,(caar clauses)
                     ,(mc-sequence->exp (cdar clauses))
                     ,(expand (cdr clauses)))])))
```

```check
(is (equal? '(if (> x 0) 'pos (if (< x 0) 'neg 'zero))
            (mc-cond->if '(cond [(> x 0) 'pos] [(< x 0) 'neg] [else 'zero]))))
(is (equal? '(if a (begin 1 2) 3) (mc-cond->if '(cond [a 1 2] [else 3]))))
(is (equal? '(if a 1 #f) (mc-cond->if '(cond [a 1]))))
(is (equal? '(neg zero pos)
            (mc-run '((define (sign n) (cond [(> n 0) 'pos] [(< n 0) 'neg] [else 'zero]))
                      (list (sign -4) (sign 0) (sign 9))))))
```

## Exercise: and, or

Define `(mc-and->if exp)` and `(mc-or->if exp)`. Each translates one level
of its form, and the evaluator translates the rest when it gets there.

- `(and)` is `#t`, `(and e)` is `e`, and `(and e1 e2 ...)` is
  `(if e1 (and e2 ...) #f)`.
- `(or)` is `#f`, `(or e)` is `e`, and `(or e1 e2 ...)` is
  `((lambda (v k) (if v v (k))) e1 (lambda () (or e2 ...)))`. This is the
  form from **Capture** above. The user's code is never inside the scope of
  `v` and `k`.

```stub
(define (mc-and->if exp)
  (not-written-yet 'mc-and->if))

(define (mc-or->if exp)
  (not-written-yet 'mc-or->if))
```

```hint
Both have the same three cases: no operands, one, and more. Test
`(null? (cdr exp))`, then `(null? (cddr exp))`.
```

```solution
(define (mc-and->if exp)
  (let ([parts (cdr exp)])
    (cond [(null? parts) #t]
          [(null? (cdr parts)) (car parts)]
          [else `(if ,(car parts) (and ,@(cdr parts)) #f)])))

(define (mc-or->if exp)
  (let ([parts (cdr exp)])
    (cond [(null? parts) #f]
          [(null? (cdr parts)) (car parts)]
          [else `((lambda (v k) (if v v (k)))
                  ,(car parts)
                  (lambda () (or ,@(cdr parts))))])))
```

```check
(is (equal? '(if a (and b c) #f) (mc-and->if '(and a b c))))
(is (equal? '(#t x) (list (mc-and->if '(and)) (mc-and->if '(and x)))))
(is (equal? '((lambda (v k) (if v v (k))) a (lambda () (or b c)))
            (mc-or->if '(or a b c))))
(is (equal? '(#f x) (list (mc-or->if '(or)) (mc-or->if '(or x)))))
(is (equal? '(3 #f 1 #f) (mc-run '((list (and 1 2 3) (and 1 #f 3) (or #f 1) (or #f #f))))))
(is (equal? '(#f 1) (mc-run '((list (and #f (car '())) (or 1 (car '())))))))
(is (equal? '(5 6) (mc-run '((define v 5) (define k 6) (list (or #f v) (or #f #f k))))))
```

## Exercise: Internal definitions

Define `(mc-scan-out-defines body)`. `body` is a list of expressions. When
it holds no definitions, return it as it is. If not, return a list of one
`let` expression:

- The `let` binds each defined name, in order, to `'*unassigned*`.
- Its body is `body` with each definition replaced by a `set!` of the
  same name to the definition's value. Other expressions stay where they
  are.

For example, `((define a 1) (define (f x) (* x a)) (f 2))` becomes

```
((let ([a '*unassigned*] [f '*unassigned*])
   (set! a 1)
   (set! f (lambda (x) (* x a)))
   (f 2)))
```

The checks run translated bodies with `mc-run`. The analyzer of the next
lesson uses `mc-scan-out-defines` on every `lambda` body.

```stub
(define (mc-scan-out-defines body)
  (not-written-yet 'mc-scan-out-defines))
```

```hint
`(filter mc-definition? body)` gives the definitions. Map
`mc-definition-name` over them for the names. Each binding is
`(list name ''*unassigned*)`. Map over `body` once more to replace each
definition with `` `(set! ,(mc-definition-name e) ,(mc-definition-value e)) ``.
```

```solution
(define (mc-scan-out-defines body)
  (let ([names (map mc-definition-name (filter mc-definition? body))])
    (if (null? names)
        body
        (list `(let ,(map (lambda (name) (list name ''*unassigned*)) names)
                 ,@(map (lambda (e)
                          (if (mc-definition? e)
                              `(set! ,(mc-definition-name e) ,(mc-definition-value e))
                              e))
                        body))))))
```

```check
(is (equal? '((* 2 3)) (mc-scan-out-defines '((* 2 3)))))
(is (equal? '((let ([a '*unassigned*] [f '*unassigned*])
                (set! a 1)
                (set! f (lambda (x) (* x a)))
                (f 2)))
            (mc-scan-out-defines '((define a 1) (define (f x) (* x a)) (f 2)))))
(is (equal? '(#t #f)
            (mc-run (mc-scan-out-defines
                     '((define (ev? k) (if (= k 0) #t (od? (- k 1))))
                       (define (od? k) (if (= k 0) #f (ev? (- k 1))))
                       (list (ev? 10) (od? 10)))))))
(is (equal? 3 (mc-run (mc-scan-out-defines '((define x 1) (set! x (+ x 2)) x)))))
(signals (mc-run (cons '(define b 100)
                       (mc-scan-out-defines '((define a b) (define b 2) a)))))
```
