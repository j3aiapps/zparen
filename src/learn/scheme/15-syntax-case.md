---
title: Transformers with syntax-case
level: advanced
reading: TSPL4, sections 8.3–8.4
---
`syntax-rules` maps patterns to templates, and that is all it can do.
`syntax-case` lets a macro run any Scheme code while it expands. It can test
the forms it receives, compute new forms, and even make new names. This
lesson shows how.

### A transformer is a procedure

The second argument of `define-syntax` is really a procedure. It takes a
**syntax object**, the form of the use, and returns the syntax object to put
in its place. `syntax-case` takes the syntax object apart with patterns, as
`syntax-rules` does.

```scheme
(define-syntax twice-of
  (lambda (stx)
    (syntax-case stx ()
      [(_ e) #'(let ([v e]) (+ v v))])))
(twice-of 21)
```

`#'template` is short for `(syntax template)`. It builds a syntax object from
the template, as a `syntax-rules` template does. Pattern variables, such as
`e`, can only be used inside `#'`.

### Syntax objects

A syntax object is a form together with what Scheme knows about where its
names come from. `syntax->datum` strips that away and gives the plain list or
symbol. `identifier?` asks whether a syntax object is a single name.

```scheme
(list (syntax->datum #'(+ 1 2)) (identifier? #'x) (identifier? #'(x)))
```

### Fenders

A clause can have a test between its pattern and its output. This test is a
**fender**. The clause is used only when the pattern matches and the fender
is true. Here the fender makes sure the first form is a variable, because
`set!` needs one:

```scheme
(define-syntax bump!
  (lambda (stx)
    (syntax-case stx ()
      [(_ x) (identifier? #'x) #'(set! x (+ x 1))]
      [(_ x n) (identifier? #'x) #'(set! x (+ x n))])))
(let ([count 1]) (bump! count) (bump! count 10) count)
```

When no clause matches, as in `(bump! 5)`, Scheme reports invalid syntax at
expansion time, before the program runs.

### with-syntax

The code of a clause runs at expansion time. `with-syntax` binds new pattern
variables to syntax objects that this code computes, so a template can use
them. Here the macro counts its forms while it expands, and the count goes
into the code as a constant:

```scheme
(define-syntax list-with-count
  (lambda (stx)
    (syntax-case stx ()
      [(_ e ...)
       (with-syntax ([n (length (syntax->datum #'(e ...)))])
         #'(list n e ...))])))
(list-with-count 'a 'b 'c)
```

### Breaking hygiene on purpose

Hygiene renames each name the template introduces. Sometimes you want the
opposite: a name that the caller's code can see. `datum->syntax` makes one.
It takes an identifier and a symbol, and returns an identifier for the symbol
with the same context as the first one. If that first identifier comes from
the use, such as the macro's keyword, the new name acts as if the caller had
written it.

```scheme
(define-syntax with-pi
  (lambda (stx)
    (syntax-case stx ()
      [(k body ...)
       (with-syntax ([pi (datum->syntax #'k 'pi)])
         #'(let ([pi 3.14159]) body ...))])))
(with-pi (* 2 pi))
```

With `#'(let ([pi 3.14159]) body ...)` alone, the template's `pi` would get a
new name, and the caller's `pi` would be unbound.

### Making new names

`datum->syntax` also makes names that appear nowhere in the use. Build the
symbol with string procedures, then turn it into an identifier. This macro
defines a variable and a procedure that sets it, named after the variable:

```scheme
(define-syntax define-flag
  (lambda (stx)
    (syntax-case stx ()
      [(_ name)
       (identifier? #'name)
       (with-syntax ([on! (datum->syntax #'name
                            (string->symbol
                             (string-append (symbol->string (syntax->datum #'name)) "-on!")))])
         #'(begin
             (define name #f)
             (define (on!) (set! name #t))))])))
(define-flag ready)
(ready-on!)
ready
```

## Exercise: Add at expansion time

Define the macro `(sum-literals e ...)`. When every `e` is a number literal,
it adds them while it expands, so the expansion is just the sum. Otherwise it
expands into `(+ e ...)`. Then `(expand '(sum-literals 1 2 3))` is `6`.

```stub
(define-syntax sum-literals
  (syntax-rules ()
    [(_ . args) (not-written-yet 'sum-literals)]))
```

```hint
Use `syntax-case` with two clauses for the same pattern, `(_ e ...)`. The
first has a fender, `(andmap number? (syntax->datum #'(e ...)))`, and its
output is the number `(apply + ...)`. A number is a valid syntax object on
its own.
```

```solution
(define-syntax sum-literals
  (lambda (stx)
    (syntax-case stx ()
      [(_ e ...)
       (andmap number? (syntax->datum #'(e ...)))
       (apply + (syntax->datum #'(e ...)))]
      [(_ e ...) #'(+ e ...)])))
```

```check
(is (eqv? 6 (eval '(sum-literals 1 2 3))))
(is (eqv? 6 (expand '(sum-literals 1 2 3))))
(is (eqv? 0 (expand '(sum-literals))))
(is (eqv? 11 (eval '(let ([x 10]) (sum-literals 1 x)))))
(is (pair? (expand '(sum-literals 1 x))))
```

## Exercise: An anaphoric if

Define the macro `(if-it test then else)`. It evaluates `test` once. If the
value is true, it evaluates `then`, where the name `it` refers to the value
of `test`. Otherwise it evaluates `else`.

```stub
(define-syntax if-it
  (syntax-rules ()
    [(_ . args) (not-written-yet 'if-it)]))
```

```hint
Make `it` with `(datum->syntax #'k 'it)`, where `k` matches the keyword, and
bind it with `with-syntax`. Then expand into a `let` that binds `it` to
`test`, around an `if`.
```

```solution
(define-syntax if-it
  (lambda (stx)
    (syntax-case stx ()
      [(k test then else)
       (with-syntax ([it (datum->syntax #'k 'it)])
         #'(let ([it test]) (if it then else)))])))
```

```check
(is (eqv? 2 (eval '(if-it (assq 'b '((a . 1) (b . 2))) (cdr it) 'none))))
(is (eq? 'none (eval '(if-it (assq 'z '((a . 1))) (cdr it) 'none))))
(is (equal? '(3 4) (eval '(if-it (memv 3 '(1 2 3 4)) it '()))))
(is (equal? '(1 1) (eval '(let ([n 0]) (if-it (begin (set! n (+ n 1)) n) (list it n) 'no)))))
```

## Exercise: A tally and its procedures

Define the macro `(define-tally name)`. It defines three things: a variable
`name` that starts at 0, a procedure `(name-add! n)` that adds `n` to it, and
a procedure `(name-reset!)` that sets it back to 0. So `(define-tally hits)`
defines `hits`, `hits-add!` and `hits-reset!`.

```stub
(define-syntax define-tally
  (syntax-rules ()
    [(_ . args) (not-written-yet 'define-tally)]))
```

```hint
Write a small helper inside the clause that takes a suffix such as `"-add!"`
and returns `(datum->syntax #'name (string->symbol ...))`. Bind both new
names with one `with-syntax`, and expand into a `begin` of three defines.
```

```solution
(define-syntax define-tally
  (lambda (stx)
    (syntax-case stx ()
      [(_ name)
       (identifier? #'name)
       (let ([named (lambda (suffix)
                      (datum->syntax #'name
                        (string->symbol
                         (string-append (symbol->string (syntax->datum #'name)) suffix))))])
         (with-syntax ([add! (named "-add!")] [reset! (named "-reset!")])
           #'(begin
               (define name 0)
               (define (add! n) (set! name (+ name n)))
               (define (reset!) (set! name 0)))))])))
```

```check
(is (eqv? 5 (eval '(let () (define-tally clicks) (clicks-add! 2) (clicks-add! 3) clicks))))
(is (eqv? 1 (eval '(let () (define-tally hits) (hits-add! 4) (hits-reset!) (hits-add! 1) hits))))
(is (eqv? 0 (eval '(let () (define-tally fresh) fresh))))
```
