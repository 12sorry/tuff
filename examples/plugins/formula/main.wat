;; formula demo plugin: math(tex) returns a fixed SVG.
;; A real plugin would typeset TeX here (KaTeX/MathJax/typst) and return SVG.
(module
  (memory (export "memory") 1)
  (data (i32.const 1024) "<svg xmlns='http://www.w3.org/2000/svg' width='120' height='40'><rect width='120' height='40' fill='#983145'/><text x='10' y='26' fill='white' font-size='20' font-family='monospace'>MATH</text></svg>")
  (func (export "alloc") (param i32) (result i32) (i32.const 2048))
  (func (export "math") (param i32 i32) (result i32) (i32.const 1024))
  (func (export "math_len") (result i32) (i32.const 199))
)
