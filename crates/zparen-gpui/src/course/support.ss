;;;; Written by ZParen's Learn panel. It runs the checks of each exercise.

(define %tests '())
(define %failures '())

(define (%fail text) (set! %failures (cons text %failures)))

;; (deftest name check ...) adds the test for the exercise that defines NAME.
(define-syntax deftest
  (syntax-rules ()
    [(_ name check ...)
     (set! %tests (append %tests (list (cons 'name (lambda () check ... (void))))))]))

;; (is test) fails when TEST is false. Written (is (equal? expected actual)),
;; or with = eqv? eq? string=? or char=?, it says what ACTUAL gave.
(define-syntax is
  (lambda (x)
    (syntax-case x ()
      [(_ (compare expected actual))
       (and (identifier? #'compare)
            (memq (syntax->datum #'compare) '(equal? eqv? eq? = string=? char=?)))
       #'(let ([want expected] [got actual])
           (unless (compare want got)
             (%fail (format "~s gave ~s, not ~s." 'actual got want))))]
      [(_ test)
       #'(unless test (%fail (format "~s is false." 'test)))])))

;; (is-false test) fails when TEST is true.
(define-syntax is-false
  (syntax-rules ()
    [(_ test) (let ([got test])
                (when got (%fail (format "~s gave ~s, not #f." 'test got))))]))

;; (signals expr) fails unless EXPR raises an exception.
(define-syntax signals
  (syntax-rules ()
    [(_ expr)
     (unless (guard (c [(not-written-yet? c) (raise c)] [#t #t]) expr #f)
       (%fail (format "~s raised no exception." 'expr)))]))

(define (%condition-text c)
  (if (condition? c)
      (call-with-string-output-port (lambda (p) (display-condition c p)))
      (format "Non-condition object raised: ~s" c)))

;; Runs THUNK for at most SECONDS, and while Chez holds less than MEMORY bytes.
;; Answers its value, or the symbol timeout or memory.
(define (%limited seconds memory thunk)
  (let ([deadline (+ (real-time) (* 1000 seconds))])
    (let loop ([engine (make-engine thunk)])
      (engine 20000
        (lambda (ticks . values) (if (null? values) (void) (car values)))
        (lambda (next)
          (cond [(> (real-time) deadline) 'timeout]
                [(> (current-memory-bytes) memory) 'memory]
                [else (loop next)]))))))

(define (%join lines)
  (if (null? (cdr lines)) (car lines) (string-append (car lines) "\n" (%join (cdr lines)))))

;; The outcome of the test for NAME: (status message).
(define (%run name thunk)
  (set! %failures '())
  (collect (collect-maximum-generation))
  (guard (c [(not-written-yet? c)
             (list 'skipped (format "~a is not written yet." (not-written-name c)))]
            [#t (list 'failed (%condition-text c))])
    (let ([result (parameterize ([current-output-port (open-output-string)])
                    (%limited 5 (* 1024 1024 1024) thunk))])
      (cond [(eq? result 'timeout)
             (list 'failed (format "~a did not finish in 5 seconds. Is there an endless loop?" name))]
            [(eq? result 'memory)
             (list 'failed (format "~a ran out of memory. Is there a recursion that never stops?" name))]
            [(pair? %failures) (list 'failed (%join (reverse %failures)))]
            [else (list 'passed "")]))))

;; Loads FILE, answering #f, or what went wrong as text.
(define (%load file)
  (guard (c [#t (%condition-text c)])
    (case (parameterize ([current-output-port (open-output-string)])
            (%limited 5 (* 1024 1024 1024) (lambda () (load file) 'loaded)))
      [(loaded) #f]
      [(timeout) "It did not finish loading in 5 seconds. Is there an endless loop?"]
      [else "It ran out of memory while loading. Is there a recursion that never stops?"])))

;; Loads each lesson in LESSONS, then runs the tests the command line names,
;; or every test. With --zparen first, it writes a line per test for ZParen.
(define (run-course lessons)
  (let* ([args (command-line-arguments)]
         [zparen? (and (pair? args) (string=? (car args) "--zparen"))]
         [names (map string->symbol (if zparen? (cdr args) args))]
         ;; In order: Chez's map may call its procedure in any order.
         [problems
          (let load-each ([files (append '("src/not-written.ss")
                                         (map (lambda (l) (string-append "src/" l ".ss")) lessons)
                                         (map (lambda (l) (string-append "tests/" l ".ss")) lessons))]
                          [found '()])
            (if (null? files)
                (reverse found)
                (let ([problem (%load (car files))])
                  (load-each (cdr files) (if problem (cons (cons (car files) problem) found) found)))))]
         [failed 0])
    (for-each (lambda (p)
                (if zparen?
                    (begin (display "ZPAREN-LOAD ") (write (list (car p) (cdr p))) (newline))
                    (begin (display "Could not load ") (display (car p)) (display ": ")
                           (display (cdr p)) (newline))))
              problems)
    (for-each
     (lambda (t)
       (when (or (null? names) (memq (car t) names))
         (let ([outcome (%run (car t) (cdr t))])
           (unless (eq? (car outcome) 'passed) (set! failed (+ failed 1)))
           (if zparen?
               (begin (display "ZPAREN-RESULT ") (write (cons (car t) outcome)) (newline))
               (begin (display (case (car outcome) [(passed) "PASS "] [(skipped) "SKIP "] [else "FAIL "]))
                      (display (car t))
                      (unless (string=? (cadr outcome) "") (display ": ") (display (cadr outcome)))
                      (newline))))))
     %tests)
    (exit (if (and (zero? failed) (null? problems)) 0 1))))
