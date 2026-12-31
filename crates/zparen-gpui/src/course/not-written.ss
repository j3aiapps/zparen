;;; Each exercise starts as a stub that calls not-written-yet. The tests skip
;;; an exercise while it does, so they show what is left to write.

(define-condition-type &not-written-yet &error
  make-not-written-yet not-written-yet?
  (name not-written-name))

(define (not-written-yet name . arguments)
  (raise (condition
          (make-not-written-yet name)
          (make-who-condition name)
          (make-message-condition "is not written yet. Write it in this lesson's file, then evaluate it"))))
