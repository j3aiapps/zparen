---
title: Definitions and conditionals
level: beginner
reading: TSPL4, sections 2.6–2.7
---
So far every expression did the same thing for any argument. This lesson
lets a procedure choose: `if` and `cond` pick an expression to evaluate,
and `and`, `or` and `not` combine tests. It also says more about `define`,
and about the three ways Scheme asks whether two values are the same.

### Top-level definitions

`define` at the top level binds a name for the rest of the session. The value
can be any value, not only a procedure.

```scheme
(define days-per-week 7)
(define (weeks->days w) (* w days-per-week))
(weeks->days 3)
```

A procedure's body can name a procedure that is not defined yet. Scheme looks
the name up when the body runs, not when the `define` is evaluated. So the
order of top-level definitions does not matter, as long as each one exists
before the first call.

```scheme
(define (quarter-of n) (half-twice n))
(define (half-twice n) (/ (/ n 2) 2))
(quarter-of 20)
```

### if

`(if test then else)` evaluates `test`. When its value is true, `if`
evaluates `then`, and otherwise it evaluates `else`. Only one of the two
runs.

```scheme
(define (absolute n)
  (if (< n 0) (- n) n))
(list (absolute -4) (absolute 9))
```

Only `#f` is false. Every other value counts as true, also `0` and `'()`.

```scheme
(list (if 0 'yes 'no) (if '() 'yes 'no) (if #f 'yes 'no))
```

### Predicates

A predicate answers `#t` or `#f`. You met `null?` and `pair?`. Others ask
what kind of value they have: `number?`, `symbol?`, `string?`,
`procedure?`. Some compare numbers: `=`, `<`, `>`, `<=`, `>=`, and `zero?`.

```scheme
(list (number? 5) (symbol? 'a) (string? 'a) (procedure? car) (zero? 0) (< 1 2 3))
```

`(< 1 2 3)` asks whether the numbers go up from left to right.

### cond

`cond` holds a list of clauses. Each clause starts with a test. `cond`
evaluates the tests in order, and returns the value of the first clause
whose test is true. A last clause that starts with `else` catches the rest.

```scheme
(define (sign-of n)
  (cond [(< n 0) 'negative]
        [(= n 0) 'zero]
        [else 'positive]))
(map sign-of '(-3 0 8))
```

A chain of `if` expressions can do the same, but `cond` is easier to read
when there are more than two cases.

### and, or, not

`not` turns `#f` into `#t`, and any other value into `#f`. `and` returns `#f`
as soon as one of its expressions is false, and otherwise the value of the
last one. `or` returns the first true value, or `#f`.

```scheme
(list (not #f) (not 3) (and 1 2 3) (and 1 #f 3) (or #f 'found) (or #f #f))
```

`and` and `or` stop as soon as they know the answer. That makes them safe
guards: here `car` runs only when the list is not empty.

```scheme
(define (starts-with-zero? lst)
  (and (pair? lst) (eqv? (car lst) 0)))
(list (starts-with-zero? '(0 1)) (starts-with-zero? '()))
```

### Three kinds of sameness

`eq?` asks whether two values are the same object. Symbols with the same
name are always the same object, and so is the empty list, so `eq?` is right
for them. `eqv?` is like `eq?`, but it also says that equal numbers and equal
characters are the same. `equal?` compares the contents: two lists or
strings with the same elements are `equal?`, even when they are two
objects.

```scheme
(list (eq? 'a 'a) (eqv? 2 2) (eq? (list 1 2) (list 1 2)) (equal? (list 1 2) (list 1 2)))
```

`(list 1 2)` makes a new list each time it runs, so the two lists are not
`eq?`. Use `eq?` for symbols, `eqv?` for numbers and characters, and `equal?`
for lists and strings.

## Exercise: Clamp a number

Define `(clamp-number x lo hi)`. It returns `lo` when `x` is less than `lo`,
`hi` when `x` is greater than `hi`, and `x` otherwise. `lo` is not greater
than `hi`.

```stub
(define (clamp-number x lo hi)
  (not-written-yet 'clamp-number))
```

```hint
A `cond` with three clauses: `(< x lo)`, `(> x hi)`, and `else`.
```

```solution
(define (clamp-number x lo hi)
  (cond [(< x lo) lo]
        [(> x hi) hi]
        [else x]))
```

```check
(is (= 0 (clamp-number -5 0 10)))
(is (= 10 (clamp-number 42 0 10)))
(is (= 7 (clamp-number 7 0 10)))
(is (= 3 (clamp-number 3 3 3)))
```

## Exercise: What kind of value

Define `(kind-of-value v)`. It returns the symbol `number` for a number,
`symbol` for a symbol, `empty` for the empty list, `pair` for a pair, and
`other` for anything else.

```stub
(define (kind-of-value v)
  (not-written-yet 'kind-of-value))
```

```solution
(define (kind-of-value v)
  (cond [(number? v) 'number]
        [(symbol? v) 'symbol]
        [(null? v) 'empty]
        [(pair? v) 'pair]
        [else 'other]))
```

```check
(is (eq? 'number (kind-of-value 3)))
(is (eq? 'symbol (kind-of-value 'x)))
(is (eq? 'empty (kind-of-value '())))
(is (eq? 'pair (kind-of-value '(1 2))))
(is (eq? 'other (kind-of-value "text")))
(is (eq? 'other (kind-of-value #f)))
```

## Exercise: Leap years

Define `(gregorian-leap? year)`. A year is a leap year when 4 divides it,
except when 100 divides it too. Years that 400 divides are leap years all the
same. Use `and`, `or` and `not`, with no `if` or `cond`. `(remainder a b)` is
what is left when `a` is divided by `b`.

```stub
(define (gregorian-leap? year)
  (not-written-yet 'gregorian-leap?))
```

```hint
The year must be divisible by 4. Then it must be either not divisible by 100,
or divisible by 400. "4 divides it" is `(zero? (remainder year 4))`.
```

```solution
(define (gregorian-leap? year)
  (and (zero? (remainder year 4))
       (or (not (zero? (remainder year 100)))
           (zero? (remainder year 400)))))
```

```check
(is (gregorian-leap? 2024))
(is (gregorian-leap? 2000))
(is-false (gregorian-leap? 1900))
(is-false (gregorian-leap? 2023))
(is (eq? #t (gregorian-leap? 1996)))
```

## Exercise: Starts with

Define `(starts-with-item? lst x)`. It returns `#t` when `lst` is not empty
and its first element is `equal?` to `x`, and `#f` otherwise. It must not
call `car` on the empty list.

```stub
(define (starts-with-item? lst x)
  (not-written-yet 'starts-with-item?))
```

```hint
Look at `starts-with-zero?` above. Use `equal?` in place of `eqv?`, so a
list as the first element works too.
```

```solution
(define (starts-with-item? lst x)
  (and (pair? lst) (equal? (car lst) x)))
```

```check
(is (starts-with-item? '(a b) 'a))
(is (starts-with-item? (list (list 1 2) 3) (list 1 2)))
(is (starts-with-item? '("hi" "there") "hi"))
(is-false (starts-with-item? '(a b) 'b))
(is-false (starts-with-item? '() 'a))
```
