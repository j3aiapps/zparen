---
title: Hashtables
level: intermediate
reading: TSPL4, section 6.13
---
An association list finds a key by walking the list, so a long list is
slow. A **hashtable** finds a key in about the same time however many keys
it holds. Use one when a program looks things up often, or when there are
many keys.

### Making a table and using it

`make-eq-hashtable` makes an empty table that compares keys with `eq?`. That
suits symbols. `hashtable-set!` stores a value under a key, and replaces the
old value if there is one. `hashtable-ref` gets the value. Its third
argument is what it returns when the key is not in the table.

```scheme
(define stock (make-eq-hashtable))
(hashtable-set! stock 'apples 12)
(hashtable-set! stock 'pears 4)
(list (hashtable-ref stock 'apples 0) (hashtable-ref stock 'plums 0))
```

A hashtable changes in place. The `!` in a name says that the procedure
changes its argument, as `set!` changes a variable.

`hashtable-contains?` asks whether a key is in the table, `hashtable-size`
counts the keys, and `hashtable-delete!` removes a key and its value.

```scheme
(hashtable-delete! stock 'pears)
(list (hashtable-contains? stock 'pears) (hashtable-contains? stock 'apples)
      (hashtable-size stock))
```

### Which equality

A table compares keys with one equality procedure. An `eq?` table is right
for symbols and wrong for strings, because two strings with the same
characters are usually two objects. Here the key and the lookup are two
strings, so the lookup misses.

```scheme
(define by-name (make-eq-hashtable))
(hashtable-set! by-name (string #\a #\b) 1)
(hashtable-ref by-name (string #\a #\b) 'missing)
```

For keys you compare with `equal?`, such as strings and lists, make the
table with `make-hashtable`. It takes a hash procedure and an equality
procedure that agree with each other: `equal-hash` with `equal?`, or
`string-hash` with `string=?`. The hash procedure turns a key into a number
that tells the table where to look. For numbers and characters,
`make-eqv-hashtable` compares keys with `eqv?`.

```scheme
(define by-text (make-hashtable equal-hash equal?))
(hashtable-set! by-text (string #\a #\b) 1)
(hashtable-set! by-text '(1 2) 'a-list-key)
(list (hashtable-ref by-text "ab" 'missing) (hashtable-ref by-text (list 1 2) 'missing))
```

### Updating a value

`(hashtable-update! table key proc default)` replaces the value under `key`
with `(proc value)`. When the key is not there, it stores `(proc default)`.
This is the usual way to count things.

```scheme
(define letters (make-eqv-hashtable))
(for-each (lambda (c) (hashtable-update! letters c (lambda (n) (+ n 1)) 0))
          (string->list "banana"))
(list (hashtable-ref letters #\a 0) (hashtable-ref letters #\n 0) (hashtable-ref letters #\z 0))
```

### Getting everything out

`hashtable-keys` returns a vector of the keys. `hashtable-entries` returns
two values: a vector of the keys, and a vector of their values in the same
order. The order itself is not defined, so sort the result when the order
matters. `(list-sort less? list)` sorts a list with a comparison procedure.

```scheme
(list-sort char<? (vector->list (hashtable-keys letters)))
```

A procedure that returns two values needs a form that receives both.
`let-values` is like `let`, but each binding names a list of variables, one
for each value.

```scheme
(let-values ([(keys counts) (hashtable-entries letters)])
  (list-sort (lambda (a b) (char<? (car a) (car b)))
             (map cons (vector->list keys) (vector->list counts))))
```

### Remembering results

A procedure that always gives the same result for the same argument can
keep its results in a table. A later call with that argument finds the
result in the table and skips the work. This is called **memoizing**. Put
the table in a `let` around the `lambda`, so that only the procedure can see
it.

```scheme
(define square-work 0)
(define remembered-square
  (let ([table (make-eqv-hashtable)])
    (lambda (n)
      (if (hashtable-contains? table n)
          (hashtable-ref table n #f)
          (let ([result (* n n)])
            (set! square-work (+ square-work 1))
            (hashtable-set! table n result)
            result)))))
(let* ([a (remembered-square 9)] [b (remembered-square 9)])
  (list a b square-work))
```

The `let*` makes the two calls happen in order. Scheme does not say in which
order it evaluates the arguments of a call, so do not put calls with side
effects in one argument list when their order matters.

## Exercise: Count the items

Define `(tally-items items)`. It returns a hashtable from each different
element of the list `items` to the number of times it is in the list.
Compare the elements with `equal?`, so that strings and lists count too.

```stub
(define (tally-items items)
  (not-written-yet 'tally-items))
```

```hint
Make the table with `(make-hashtable equal-hash equal?)`. Then, for each
item, `hashtable-update!` its count with a procedure that adds 1, from a
default of 0. Return the table.
```

```solution
(define (tally-items items)
  (let ([table (make-hashtable equal-hash equal?)])
    (for-each (lambda (x) (hashtable-update! table x (lambda (n) (+ n 1)) 0))
              items)
    table))
```

```check
(is (= 3 (hashtable-ref (tally-items '(a b a c a)) 'a 0)))
(is (= 1 (hashtable-ref (tally-items '(a b a c a)) 'c 0)))
(is (= 2 (hashtable-ref (tally-items (list "ox" "yak" "ox")) (string-append "o" "x") 0)))
(is (= 2 (hashtable-size (tally-items '((1 2) (1 2) (3))))))
(is (= 0 (hashtable-size (tally-items '()))))
```

## Exercise: Group words by length

Define `(group-words-by-length words)`. `words` is a list of strings. It
returns a list with one entry for each length: a list of the length and then
the words of that length, in the order they came in `words`. Sort the
entries from the shortest length to the longest.

```stub
(define (group-words-by-length words)
  (not-written-yet 'group-words-by-length))
```

```hint
Use an `eqv?` table keyed by `string-length`. `hashtable-update!` each
length with `(lambda (ws) (cons w ws))` and a default of `'()`. That makes
each group backwards, so `reverse` it at the end. Get the lengths and groups
with `hashtable-entries`, `cons` each length onto its group, and sort by
`car`.
```

```solution
(define (group-words-by-length words)
  (let ([groups (make-eqv-hashtable)])
    (for-each (lambda (w)
                (hashtable-update! groups (string-length w) (lambda (ws) (cons w ws)) '()))
              words)
    (let-values ([(lengths lists) (hashtable-entries groups)])
      (list-sort (lambda (a b) (< (car a) (car b)))
                 (map (lambda (n ws) (cons n (reverse ws)))
                      (vector->list lengths)
                      (vector->list lists))))))
```

```check
(is (equal? '((2 "ox" "be") (3 "cat" "dog")) (group-words-by-length '("ox" "cat" "be" "dog"))))
(is (equal? '((1 "a") (5 "hello")) (group-words-by-length '("hello" "a"))))
(is (equal? '((0 "" "")) (group-words-by-length '("" ""))))
(is (equal? '() (group-words-by-length '())))
```

## Exercise: Memoize a procedure

Define `(memoize-unary f)`. `f` is a procedure of one argument. It returns a
new procedure of one argument that gives the same results as `f`, but calls
`f` only once for each different argument, compared with `equal?`. It must
also remember a result of `#f`. Each procedure that `memoize-unary` returns
has a table of its own.

```stub
(define (memoize-unary f)
  (not-written-yet 'memoize-unary))
```

```hint
Make the table in a `let`, then return a `lambda`. Ask the table with
`hashtable-contains?`, not by testing what `hashtable-ref` returns, so that
a stored `#f` counts as found.
```

```solution
(define (memoize-unary f)
  (let ([table (make-hashtable equal-hash equal?)])
    (lambda (x)
      (if (hashtable-contains? table x)
          (hashtable-ref table x #f)
          (let ([result (f x)])
            (hashtable-set! table x result)
            result)))))
```

```check
(let* ([calls 0]
       [fast (memoize-unary (lambda (n) (set! calls (+ calls 1)) (* n n)))]
       [a (fast 4)]
       [b (fast 4)]
       [calls-after-two calls]
       [c (fast 5)])
  (is (equal? '(16 16 25 1 2) (list a b c calls-after-two calls))))
(let* ([calls 0]
       [fast (memoize-unary (lambda (x) (set! calls (+ calls 1)) #f))])
  (fast 'a)
  (fast 'a)
  (is (= 1 calls)))
(let* ([calls 0]
       [fast (memoize-unary (lambda (l) (set! calls (+ calls 1)) (length l)))])
  (fast (list 1 2 3))
  (fast (list 1 2 3))
  (is (= 1 calls)))
(let ([up (memoize-unary (lambda (n) (+ n 1)))]
      [down (memoize-unary (lambda (n) (- n 1)))])
  (is (equal? '(6 4) (list (up 5) (down 5)))))
```

## Exercise: Paths through a grid

A walker starts at one corner of a grid and goes to the opposite corner. It
takes `rows` steps down and `cols` steps right, in any order. Define
`(count-grid-paths rows cols)`, which returns the number of different
orders. When `rows` or `cols` is 0, there is only one path. Otherwise the
first step is down or right, so the count is the count for `rows - 1` and
`cols`, plus the count for `rows` and `cols - 1`.

That recursion asks for the same counts again and again, so it is far too
slow for a 30 by 30 grid. Keep each count in a table the first time you work
it out.

```stub
(define (count-grid-paths rows cols)
  (not-written-yet 'count-grid-paths))
```

```hint
Make an `equal?` table inside the procedure, and do the recursion in a named
`let` with variables `r` and `c`. Use `(cons r c)` as the key. Before you
add the two smaller counts, look in the table, and after you add them, store
the sum.
```

```solution
(define (count-grid-paths rows cols)
  (let ([table (make-hashtable equal-hash equal?)])
    (let walk ([r rows] [c cols])
      (cond
        [(or (= r 0) (= c 0)) 1]
        [(hashtable-contains? table (cons r c)) (hashtable-ref table (cons r c) 0)]
        [else
         (let ([n (+ (walk (- r 1) c) (walk r (- c 1)))])
           (hashtable-set! table (cons r c) n)
           n)]))))
```

```check
(is (= 1 (count-grid-paths 0 5)))
(is (= 1 (count-grid-paths 4 0)))
(is (= 6 (count-grid-paths 2 2)))
(is (= 10 (count-grid-paths 2 3)))
(is (= 601080390 (count-grid-paths 16 16)))
(is (= 118264581564861424 (count-grid-paths 30 30)))
```
