# Automatic full-adder layout

The [original MCP request](full-adder-request.json) describes ten parts and
eight nets. It provides explicit pin indices and leaves placement to the
server. The [compact-placement baseline](full-adder-baseline.logicraft)
was saved at commit `2fd2c2c`. R8 reports at First AND, Second AND, and
Carry OR. Trying all three suggested swaps brings crossings from five to
two and clears the layout findings.

The [hand-routed reference](full-adder-reference.logicraft) shows a straight
upper SUM route and unobstructed terminal approaches. Compare its
[screenshot](full-adder-reference.png) with the authored board. Both designs
have the same eight truth-table rows and zero electrical findings.

| Full adder | Crossings | Bends | Span | Wire length | Layout findings |
| --- | ---: | ---: | ---: | ---: | ---: |
| Compact-placement baseline | 5 | 15 | 720 | 3540 | 3 |
| Hand-routed reference | 0 | 9 | 960 | 3040 | 0 |

Span is the distance between the leftmost and rightmost terminal pins.
Span and wire length are in circuit units.
