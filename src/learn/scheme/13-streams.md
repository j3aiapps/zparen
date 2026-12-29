---
title: Delayed evaluation and streams
level: intermediate
reading: TSPL4, section 5.7
---
Scheme evaluates the arguments of a procedure before it calls the
procedure. Sometimes you want to put the work off: compute a value only if
something needs it, and only once. `delay` and `force` do that. With them
you can make a list whose elements are computed when you ask for them, even
a list with no end.

### delay and force

`(delay expr)` does not evaluate `expr`. It returns a **promise**, an object
that keeps `expr` until later. `(force promise)` evaluates `expr` the first
time and saves the value. Each later `force` returns the saved value and
does not evaluate `expr` again.

```scheme
(define answer (delay (begin (display "working... ") (* 6 7))))
(force answer)
```

Force it again. It returns 42 and prints nothing, because the work is done.

```scheme
(force answer)
```

`delay` is a special form, as `if` is. It is not a procedure, so Scheme
does not evaluate its argument first. Some Schemes also have
`(make-promise value)`, for a promise whose value is already known. Chez
does not, and `(delay value)` does the same job.

### Streams

A **stream** is like a list, but the rest of each pair is a promise. The
rest is computed only when you ask for it. The empty list ends a stream
that has an end. The provided code gives names to the two parts:
`stream-first` takes the element, and `stream-rest` forces the promise to
get the rest of the stream.

```given
(define (stream-first s) (car s))

(define (stream-rest s) (force (cdr s)))

(define (naturals-from n)
  (cons n (delay (naturals-from (+ n 1)))))
```

Make a stream with `cons` and `delay`. This one has two elements.

```scheme
(define two-items (cons 1 (delay (cons 2 (delay '())))))
(list (stream-first two-items)
      (stream-first (stream-rest two-items))
      (stream-rest (stream-rest two-items)))
```

### Infinite streams

`(naturals-from n)`, in the provided code, returns the stream of every
integer from `n` up. It has no end, and that is safe. Each call makes one
pair, and the rest waits in a promise until something forces it.

```scheme
(define naturals (naturals-from 0))
(stream-first (stream-rest (stream-rest (stream-rest naturals))))
```

A procedure that makes a new stream from an old one must also delay its
rest. If it did not, it would try to walk the whole infinite stream. This
one adds the same number to each element.

```scheme
(define (stream-add-to s k)
  (if (null? s)
      '()
      (cons (+ k (stream-first s))
            (delay (stream-add-to (stream-rest s) k)))))
(stream-first (stream-rest (stream-add-to naturals 100)))
```

Because `force` saves its value, each pair of a stream is made only once,
however many times you walk the stream.

## Exercise: A promise by hand

A promise is a procedure of no arguments with a memory. Define
`(make-once thunk)`, where `thunk` is a procedure of no arguments. It
returns a procedure of no arguments. The first call to that procedure calls
`thunk` and saves its result. Each later call returns the saved result and
does not call `thunk`. Making the procedure must not call `thunk`, and a
saved result of `#f` counts as saved.

```stub
(define (make-once thunk)
  (not-written-yet 'make-once))
```

```hint
Keep two variables in a `let` around the `lambda`: whether `thunk` has run,
and its result. Use `set!` to change them on the first call.
```

```solution
(define (make-once thunk)
  (let ([done? #f] [result #f])
    (lambda ()
      (unless done?
        (set! result (thunk))
        (set! done? #t))
      result)))
```

```check
(let* ([calls 0]
       [p (make-once (lambda () (set! calls (+ calls 1)) 'done))]
       [a (p)]
       [b (p)])
  (is (equal? '(done done 1) (list a b calls))))
(let* ([calls 0]
       [p (make-once (lambda () (set! calls (+ calls 1)) #f))])
  (p)
  (p)
  (is (= 1 calls)))
(let ([calls 0])
  (is (procedure? (make-once (lambda () (set! calls (+ calls 1))))))
  (is (= 0 calls)))
```

## Exercise: Take the first elements

Define `(stream-take s n)`. It returns a list of the first `n` elements of
the stream `s`, or of all of them when `s` has fewer than `n`. Do not force
more of the stream than you need: after the `n`th element, leave the rest
alone.

```stub
(define (stream-take s n)
  (not-written-yet 'stream-take))
```

```hint
Stop when `n` is 0 or the stream is empty. Otherwise `cons` the first
element onto the result for the rest and `n - 1`. To force no more than you
need, do not call `stream-rest` when `n` is 1.
```

```solution
(define (stream-take s n)
  (if (or (= n 0) (null? s))
      '()
      (cons (stream-first s)
            (if (= n 1)
                '()
                (stream-take (stream-rest s) (- n 1))))))
```

```check
(is (equal? '(0 1 2 3 4) (stream-take (naturals-from 0) 5)))
(is (equal? '() (stream-take (naturals-from 0) 0)))
(is (equal? '(1 2) (stream-take (cons 1 (delay (cons 2 (delay '())))) 10)))
(is (equal? '(7) (stream-take (cons 7 (delay (error 'stream-take "forced too far"))) 1)))
```

## Exercise: Keep some elements

Define `(stream-keep keep? s)`. It returns the stream of the elements of `s`
for which `keep?` is true, in order. It must work on an infinite stream, so
it must delay the rest of each pair it makes.

```stub
(define (stream-keep keep? s)
  (not-written-yet 'stream-keep))
```

```hint
There are three cases. The empty stream gives the empty stream. When the
first element passes, `cons` it onto a `delay` of the call for the rest.
When it does not, return the call for the rest, with no `delay`, so that the
result starts with an element that passes.
```

```solution
(define (stream-keep keep? s)
  (cond [(null? s) '()]
        [(keep? (stream-first s))
         (cons (stream-first s)
               (delay (stream-keep keep? (stream-rest s))))]
        [else (stream-keep keep? (stream-rest s))]))
```

```check
(is (equal? '(0 2 4 6) (stream-take (stream-keep even? (naturals-from 0)) 4)))
(is (equal? '(3 6 9) (stream-take (stream-keep (lambda (n) (= 0 (modulo n 3))) (naturals-from 1)) 3)))
(is (equal? '(2) (stream-take (stream-keep even? (cons 1 (delay (cons 2 (delay (cons 3 (delay '()))))))) 5)))
(is (equal? '() (stream-keep even? '())))
```

## Exercise: The Fibonacci stream

Define `(fibonacci-stream)`. It returns the infinite stream of the Fibonacci
numbers: 0, 1, and then each number is the sum of the two before it. So the
stream starts 0, 1, 1, 2, 3, 5, 8.

```stub
(define (fibonacci-stream)
  (not-written-yet 'fibonacci-stream))
```

```hint
Use a named `let` with two variables, `a` and `b`, the next two numbers. It
returns a pair of `a` and a `delay` of the loop with `b` and `(+ a b)`.
```

```solution
(define (fibonacci-stream)
  (let next ([a 0] [b 1])
    (cons a (delay (next b (+ a b))))))
```

```check
(is (equal? '(0 1 1 2 3 5 8 13) (stream-take (fibonacci-stream) 8)))
(is (= 12586269025 (list-ref (stream-take (fibonacci-stream) 51) 50)))
(is (equal? '(0 2 8 34) (stream-take (stream-keep even? (fibonacci-stream)) 4)))
```
