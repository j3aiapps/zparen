---
title: Exceptions and conditions
level: advanced
reading: TSPL4, chapter 11
---
When something goes wrong, a Scheme program **raises** an exception. Any
value can be raised. The system raises **conditions**: values that describe
what happened, such as who complained, a message, and the values involved.
This lesson shows how to raise exceptions, catch them, and read and make
conditions.

### raise and guard

`raise` raises any value. `guard` catches it. Its first part names a
variable for the raised value and has clauses like those of `cond`. Scheme
tries the clauses in order. The first clause whose test is true gives the
value of the whole `guard`.

```scheme
(guard (e [(symbol? e) (list 'caught e)])
  (+ 1 (raise 'oops)))
```

The `(+ 1 ...)` never finishes. Control leaves it as soon as `raise` runs.
When no clause matches, `guard` raises the value again, for an outer handler
to catch. An `else` clause matches everything.

```scheme
(guard (e [(string? e) 'a-string]
          [else (list 'something-else e)])
  (raise 42))
```

### error and its condition

`(error who message irritant ...)` raises a condition. `who` names the
procedure that complains, `message` is a string, and the **irritants** are the
values that caused the trouble. Three procedures read them back:

```scheme
(guard (e [(error? e)
           (list (condition-who e) (condition-message e) (condition-irritants e))])
  (error 'withdraw "not enough money" 50 20))
```

### Condition types

Every condition has one or more **condition types**, and each type has a
predicate. `error` makes a condition of type `&error`, with `&who`,
`&message` and `&irritants` parts. A procedure that gets a bad argument, such
as `car` given a number, raises an `&assertion`. So does `assert` when its
test is false, and `assertion-violation`, which takes the same arguments as
`error`.

```scheme
(guard (e [#t (list (assertion-violation? e) (error? e) (message-condition? e))])
  (vector-ref (vector 1 2) 5))
```

Chez writes its own messages as `format` strings, with `~s` where an
irritant goes. To get the text Chez would print, give the message and the
irritants to `format`:

```scheme
(guard (e [(message-condition? e)
           (apply format #f (condition-message e) (condition-irritants e))])
  (car 5))
```

Catch the kinds of condition you expect, and let the others go on. A clause
that catches everything also hides mistakes you did not plan for.

### Making a condition type

`define-condition-type` defines a new type, as `define-record-type` does
for records. It takes the type's name, its parent type, a constructor, a
predicate, and a list of fields with their accessors. By custom the name
starts with `&`.

```scheme
(define-condition-type &too-cold &condition
  make-too-cold too-cold?
  (degrees too-cold-degrees))
(guard (e [(too-cold? e) (list 'brr (too-cold-degrees e))])
  (raise (make-too-cold -40)))
```

`condition` joins several conditions into one, which has all their types.
Here one value is both a `&too-cold` and a `&message`:

```scheme
(let ([c (condition (make-too-cold -5) (make-message-condition "wear a coat"))])
  (list (too-cold? c) (message-condition? c) (condition-message c)))
```

### with-exception-handler

`guard` jumps out of the code that raised. `with-exception-handler` does
not. It takes a handler procedure and a thunk, and calls the thunk. When the
thunk raises, Scheme calls the handler with the raised value, right where the
raise happened.

With `raise-continuable`, the handler's return value becomes the value of
the `raise-continuable` call, and the thunk goes on:

```scheme
(with-exception-handler
 (lambda (c) 10)
 (lambda () (+ 1 (raise-continuable 'need-a-number))))
```

With `raise`, the handler must not return. If it does, Scheme raises a new
exception, a `&non-continuable` violation:

```scheme
(guard (e [(non-continuable-violation? e) 'handler-returned])
  (with-exception-handler
   (lambda (c) 10)
   (lambda () (+ 1 (raise 'stop)))))
```

While the handler runs, the handler outside it is in effect. So a handler
that does not want a value can pass it on with `(raise-continuable c)`, and
an outer handler can still answer it.

### Settings with defaults

This code, for the exercises, looks up a setting in an alist. When the
setting is missing, `setting-ref` raises a `&missing-setting` condition with
`raise-continuable`, and uses whatever value a handler returns.

```given
(define-condition-type &missing-setting &condition
  make-missing-setting missing-setting?
  (key missing-setting-key))

(define (setting-ref key settings)
  (let ([entry (assq key settings)])
    (if entry
        (cdr entry)
        (raise-continuable (make-missing-setting key)))))
```

A handler can answer for the missing setting:

```scheme
(with-exception-handler
 (lambda (c) (if (missing-setting? c) 'from-handler (raise-continuable c)))
 (lambda () (list (setting-ref 'color '((color . red))) (setting-ref 'size '()))))
```

## Exercise: A checked square root

Define `(checked-sqrt x)`, which returns `(sqrt x)`. When `x` is negative, it
raises an error with `error` instead: the who is `checked-sqrt`, the message
is `"negative input"`, and the one irritant is `x`.

```stub
(define (checked-sqrt x)
  (not-written-yet 'checked-sqrt))
```

```hint
`(if (< x 0) (error 'checked-sqrt "negative input" x) (sqrt x))`.
```

```solution
(define (checked-sqrt x)
  (if (< x 0)
      (error 'checked-sqrt "negative input" x)
      (sqrt x)))
```

```check
(is (= 3 (checked-sqrt 9)))
(is (= 0 (checked-sqrt 0)))
(is (equal? '(checked-sqrt "negative input" (-4))
            (guard (e [(and (error? e) (irritants-condition? e))
                       (list (condition-who e) (condition-message e) (condition-irritants e))])
              (checked-sqrt -4))))
```

## Exercise: Describe what went wrong

Define `(describe-failure thunk)`, which calls `thunk` and describes the
result as a list:

- If `thunk` returns a value `v`, the result is `(ok v)`.
- If it raises a condition with a message, the result is the message
  followed by the irritants, if the condition has any.
- If it raises anything else, a value that is not a condition or a
  condition with no message, the result is `(raised x)`, with the raised
  value `x`.

```stub
(define (describe-failure thunk)
  (not-written-yet 'describe-failure))
```

```hint
Put `(list 'ok (thunk))` inside a `guard`. Its first clause tests
`message-condition?`, and uses `irritants-condition?` to decide whether to
add `(condition-irritants e)`. An `else` clause makes the `raised` list.
```

```solution
(define (describe-failure thunk)
  (guard (e [(message-condition? e)
             (cons (condition-message e)
                   (if (irritants-condition? e) (condition-irritants e) '()))]
            [else (list 'raised e)])
    (list 'ok (thunk))))
```

```check
(is (equal? '(ok 3) (describe-failure (lambda () (+ 1 2)))))
(is (equal? '("bad size" 7 big) (describe-failure (lambda () (error 'resize "bad size" 7 'big)))))
(is (equal? '("no irritants here") (describe-failure (lambda () (raise (make-message-condition "no irritants here"))))))
(is (equal? '(raised oops) (describe-failure (lambda () (raise 'oops)))))
(is (let ([c (make-who-condition 'someone)])
      (equal? (list 'raised c) (describe-failure (lambda () (raise c))))))
```

## Exercise: Defaults for missing settings

This exercise uses `setting-ref`, from the section on settings above.
Define `(call-with-setting-defaults defaults thunk)`. It calls `thunk` with a
handler in effect. For a missing setting whose key is in the alist
`defaults`, the handler returns the default, so `setting-ref` returns it and
`thunk` goes on. For anything else, a key with no default or any other
raised value, the handler passes the value on with `raise-continuable`.

```stub
(define (call-with-setting-defaults defaults thunk)
  (not-written-yet 'call-with-setting-defaults))
```

```hint
Use `with-exception-handler`. In the handler, test
`(and (missing-setting? c) (assq (missing-setting-key c) defaults))`. Return
the `cdr` of that entry, or else `(raise-continuable c)`.
```

```solution
(define (call-with-setting-defaults defaults thunk)
  (with-exception-handler
   (lambda (c)
     (let ([entry (and (missing-setting? c) (assq (missing-setting-key c) defaults))])
       (if entry (cdr entry) (raise-continuable c))))
   thunk))
```

```check
(is (= 3 (call-with-setting-defaults '((retries . 3)) (lambda () (setting-ref 'retries '())))))
(is (equal? '(8080 "example.org")
            (call-with-setting-defaults '((port . 8080))
              (lambda ()
                (let* ([settings '((host . "example.org"))]
                       [port (setting-ref 'port settings)]
                       [host (setting-ref 'host settings)])
                  (list port host))))))
(is (eq? 'given (call-with-setting-defaults '((mode . default)) (lambda () (setting-ref 'mode '((mode . given)))))))
(is (eq? 'user (guard (e [(missing-setting? e) (missing-setting-key e)])
                 (call-with-setting-defaults '((port . 1)) (lambda () (setting-ref 'user '()))))))
(is (equal? '(caught x) (guard (e [(symbol? e) (list 'caught e)])
                          (call-with-setting-defaults '() (lambda () (raise 'x))))))
```

## Exercise: Out of stock

Define a condition type `&out-of-stock`, whose parent is `&error`, with one
field `short-by`. Its constructor is `make-out-of-stock`, its predicate
`out-of-stock?`, and its accessor `out-of-stock-short-by`.

Then define `(take-from-stock have want)`. When `have` is at least `want`, it
returns what is left, `have` less `want`. Otherwise it raises one condition
that is both an `&out-of-stock`, short by `want` less `have`, and a
`&message` with the message `"not enough in stock"`.

```stub
(define (take-from-stock have want)
  (not-written-yet 'take-from-stock))
```

```hint
Write the `define-condition-type` above the procedure. Raise
`(condition (make-out-of-stock ...) (make-message-condition ...))`.
```

```solution
(define-condition-type &out-of-stock &error
  make-out-of-stock out-of-stock?
  (short-by out-of-stock-short-by))

(define (take-from-stock have want)
  (if (>= have want)
      (- have want)
      (raise (condition (make-out-of-stock (- want have))
                        (make-message-condition "not enough in stock")))))
```

```check
(is (= 3 (take-from-stock 10 7)))
(is (= 0 (take-from-stock 5 5)))
(is (= 4 (guard (e [(out-of-stock? e) (out-of-stock-short-by e)]) (take-from-stock 2 6))))
(is (string=? "not enough in stock" (guard (e [(out-of-stock? e) (condition-message e)]) (take-from-stock 0 1))))
(is (guard (e [(out-of-stock? e) (error? e)]) (take-from-stock 0 1)))
```
