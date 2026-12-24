from: merge F3-03c
finding: One test failed once in `just test` right after the merge while a docker build loaded the machine; three reruns passed; the test was not identified
severity: P2
closed-by: F3-08 · not identified: a local run kept no log; its two known load flakes (files.rs, apps.rs rows f3-05-r1-01, f3-05-r2-01) are fixed, and 8 suite runs, two at a time, failed no other test
decision: 
