# Field Notes on Reading Plain Files

Notes kept in Markdown carry more than paragraphs: a [table of measurements](#measurements), a [checklist](#before-printing), and ~~perfect~~ honest sources [1]. Everything below is set from one ordinary file.

## Measurements

| Setting | Leading | Measure (px) | Remarks |
|:--------|:-------:|-------------:|:--------|
| *Narrow* column | 24 | 456 | Lines break often, so the eye returns quickly [2] |
| **Book** column | 28 | 660 | The measure of a trade paperback; see the [type scale](https://example.com/type-scale) |
| Wide column | 32 | 1,024 | ~~Recommended~~ too long for steady reading |
| Terminal, `80` columns | 20 | 1,280 | Inherited from punched cards |

Each row was read for one quiet hour. The width of a measure decides how far the eye must travel back.

### Method

Two readers worked through the same chapter.

#### Apparatus and light

A north window, one lamp, and `reader --snap` for the record.

##### Exceptions

Pages with figures were left out.

###### A smaller note

Nothing here changes the result.

## Before printing

- Check the structure
  - headings in order
  - no orphaned lists
    1. first the outer level
    2. then what it holds, which may run on for longer than a single line of the measure allows
- Check the details
- [x] Set the ***title page***
- [ ] Verify every citation
- [ ] Ask about the paper stock, which arrived later than promised and in a slightly warmer shade

1. Build the archive:

   ```sh
   cargo run -p reader -- notes.md
     --size 1280x800
   ```

2. Read it once on paper.

> A page should be opened with patience.
>
> > And closed with a question.
>
> Between the two, keep a list:
>
> - what was clear
> - what was not

---

## Loose ends

![A lamp beside an open book](lamp.png)

A formula stays as it was written:

$$
E = \sum_i w_i x_i
$$

<aside class="note">Raw HTML is shown, not run.</aside>

Write to <editor@example.com>, visit https://example.com/archive/2026/field-notes/index.html, or open the [companion notes](companion.md). Then go [back to the measurements](#measurements).

[1]: Bringhurst, *The Elements of Typographic Style*. Tables follow the same rules as prose.
[2]: Compare [1] on the ragged margin.
