---
title: Syntactic extension with syntax-rules
level: advanced
reading: TSPL4, sections 3.1 and 8.1–8.2
---
A procedure receives the values of its arguments. A **syntactic extension**,
or macro, receives the forms themselves and rewrites them into other forms.
Scheme expands every macro before it evaluates the code. Much of the language
you have used, such as `let`, `and`, `cond` and `when`, is built this way on
top of a small core.

### define-syntax and syntax-rules

`define-syntax` binds a keyword to a transformer. `syntax-rules` makes a
transformer from rules. Each rule has a **pattern** and a **template**. When
a use of the keyword matches the pattern, Scheme replaces it with the
template.

```scheme
(define-syntax when-positive
  (syntax-rules ()
    [(_ n body1 body2 ...)
     (if (> n 0) (begin body1 body2 ...) #f)]))
(when-positive 5 'big 'and-positive)
```

The `_` in the pattern stands for the keyword itself. `n`, `body1` and
`body2` are **pattern variables**: each one matches a form of the use, and
the template puts that form where the variable appears.

### Ellipses

`...` after a pattern variable matches zero or more forms. In the template,
the same `...` repeats what comes before it once for each form. This pattern
asks for at least one body form, because `body1` must match one.

```scheme
(define-syntax squares-of
  (syntax-rules ()
    [(_ e ...) (list (let ([v e]) (* v v)) ...)]))
(squares-of 1 2 (+ 1 2))
```

An ellipsis can follow a whole subpattern. Here `[name val] ...` matches a
list of bindings, and the template uses the names and the values apart. This
is how `let` can be written in terms of `lambda`:

```scheme
(define-syntax let-via-lambda
  (syntax-rules ()
    [(_ ([name val] ...) body1 body2 ...)
     ((lambda (name ...) body1 body2 ...) val ...)]))
(let-via-lambda ([a 1] [b 2]) (+ a b))
```

### Several rules, and recursion

Scheme tries the rules in order and uses the first one that matches. A
template may use the macro itself, so a macro can take its forms apart one at
a time, as a recursive procedure does with a list.

```scheme
(define-syntax all-of
  (syntax-rules ()
    [(_) #t]
    [(_ e) e]
    [(_ e1 e2 ...) (if e1 (all-of e2 ...) #f)]))
(list (all-of) (all-of 1 2 3) (all-of 1 #f (error 'all-of "not reached")))
```

`expand` shows what a use turns into, after every macro in it is expanded:

```scheme
(expand '(all-of a b c))
```

### Literals

The list after `syntax-rules` names **literals**: words that must appear as
they are, such as `else` in `cond`. A literal in a pattern matches only that
word.

```scheme
(define-syntax if-then
  (syntax-rules (then else)
    [(_ test then e1 else e2) (if test e1 e2)]))
(if-then (> 3 2) then 'yes else 'no)
```

### Why a macro and not a procedure

A procedure call evaluates every argument first. `all-of` above stops at the
first false form, and a procedure cannot do that. A procedure also cannot
bind a name for its caller, or change the caller's variables. This procedure
only changes its own copies of the values:

```scheme
(define (swap-proc a b)
  (let ([t a]) (set! a b) (set! b t)))
(let ([x 1] [y 2]) (swap-proc x y) (list x y))
```

So write a procedure when you can. Write a macro when you need control over
evaluation, or a new binding form.

### Hygiene

A template can introduce its own names, such as `t` here. Scheme renames
them, so they never clash with the names in the forms of the use:

```scheme
(define-syntax or-two
  (syntax-rules ()
    [(_ a b) (let ([t a]) (if t t b))]))
(let ([t 5]) (or-two #f t))
```

The answer is 5. If the macro's `t` had captured the caller's `t`, it would
be `#f`. The other half of hygiene is also true: `let` and `if` in the
template mean what they meant where the macro was defined, even where the
caller has bound those names.

```scheme
(let ([if list]) (or-two #f 7))
```

Macros with this property are **hygienic**. `syntax-rules` macros are always
hygienic.

## Exercise: Swap two variables

Define the macro `(swap-vars! a b)`. `a` and `b` are variables. It exchanges
their values. It must work even when the caller's variables are named `tmp`,
or whatever name you use inside the template.

```stub
(define-syntax swap-vars!
  (syntax-rules ()
    [(_ . args) (not-written-yet 'swap-vars!)]))
```

```hint
Keep the old value of `a` in a variable of the template, then `set!` each
variable. Hygiene keeps your variable apart from the caller's.
```

```solution
(define-syntax swap-vars!
  (syntax-rules ()
    [(_ a b) (let ([tmp a]) (set! a b) (set! b tmp))]))
```

```check
(is (equal? '(2 1) (eval '(let ([a 1] [b 2]) (swap-vars! a b) (list a b)))))
(is (equal? '(y x) (eval '(let ([tmp 'x] [other 'y]) (swap-vars! tmp other) (list tmp other)))))
(is (equal? '(y x) (eval '(let ([other 'x] [tmp 'y]) (swap-vars! other tmp) (list other tmp)))))
```

## Exercise: Bindings in order

Define the macro `(let-in-order ([name val] ...) body1 body2 ...)`. It works
like `let`, but each `val` can use the names bound before it, as `let*`
does. Write it as a recursive macro that expands into nested `let` forms. Do
not use `let*`.

```stub
(define-syntax let-in-order
  (syntax-rules ()
    [(_ . args) (not-written-yet 'let-in-order)]))
```

```hint
Two rules. With no bindings, expand into `(let () body1 body2 ...)`. With a
first binding and the rest, bind the first with `let`, and put a
`let-in-order` of the rest inside it.
```

```solution
(define-syntax let-in-order
  (syntax-rules ()
    [(_ () body1 body2 ...) (let () body1 body2 ...)]
    [(_ ([name val] more ...) body1 body2 ...)
     (let ([name val]) (let-in-order (more ...) body1 body2 ...))]))
```

```check
(is (equal? '(1 2 20) (eval '(let-in-order ([a 1] [b (+ a 1)] [c (* b 10)]) (list a b c)))))
(is (eqv? 5 (eval '(let-in-order () 5))))
(is (equal? '(2 1) (eval '(let ([x 1]) (let-in-order ([x (+ x 1)] [y (- x 1)]) (list x y))))))
(is (eqv? 9 (eval '(let-in-order ([a 1]) (set! a 9) a))))
```

## Exercise: Rotate variables

Define the macro `(rotate-vars! v1 v2 ...)`. It takes one or more variables
and moves each value one place to the left: `v1` gets the value of `v2`, `v2`
gets the value of `v3`, and the last variable gets the old value of `v1`.
With one variable it does nothing.

```stub
(define-syntax rotate-vars!
  (syntax-rules ()
    [(_ . args) (not-written-yet 'rotate-vars!)]))
```

```hint
Swapping `a` and `b`, then rotating `b c ...`, rotates `a b c ...`. Write
the swap inside the template with a `let`, then call `rotate-vars!` again on
the rest. One variable is the base case.
```

```solution
(define-syntax rotate-vars!
  (syntax-rules ()
    [(_ a) (void)]
    [(_ a b more ...)
     (begin
       (let ([tmp a]) (set! a b) (set! b tmp))
       (rotate-vars! b more ...))]))
```

```check
(is (equal? '(b c a) (eval '(let ([x 'a] [y 'b] [z 'c]) (rotate-vars! x y z) (list x y z)))))
(is (equal? '(2 1) (eval '(let ([p 1] [q 2]) (rotate-vars! p q) (list p q)))))
(is (equal? '(2 3 4 1) (eval '(let ([a 1] [b 2] [c 3] [d 4]) (rotate-vars! a b c d) (list a b c d)))))
(is (equal? '(c a b) (eval '(let ([x 'a] [y 'b] [z 'c]) (rotate-vars! x y z) (rotate-vars! x y z) (list x y z)))))
```
