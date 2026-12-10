"""Regenerate theme_vectors.json from the design team's reference derivation.

    python crates/app/tests/data/theme_vectors.py

`design/redesign/tools/derive.py` is the reference implementation of SPEC.md
section 4. This script runs it, unmodified, over four sets of inputs and writes
what it returns, so that `theme::derive` in Rust can be held to the exact RGB
value rather than to "looks about right":

1. the ten built-in themes as shipped (the same numbers as SPEC.md Appendix A);
2. each of those under each of the eight accent swatches;
3. accents and themes nobody would ship - chosen to fail their thresholds -
   because the built-ins need no nudging at all and would leave every nudge
   loop untested;
4. a seeded random batch, which is not a set of themes but a set of inputs.

Nothing here is read at run time. The JSON is committed; this file is how it was
made, and how to make it again when derive.py changes.
"""
import json
import os
import random
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.normpath(os.path.join(HERE, '..', '..', '..', '..'))
TOOLS = os.path.join(ROOT, 'design', 'redesign', 'tools')

# derive.py opens seeds.json relative to the working directory when imported.
os.chdir(TOOLS)
sys.path.insert(0, TOOLS)
import derive as D  # noqa: E402

ORDER = [
    'bg_canvas', 'bg_rail', 'bg_surface', 'bg_surface_hover', 'bg_raised', 'bg_input', 'bg_code',
    'bg_scrim', 'bg_selected',
    'border_subtle', 'border_strong', 'border_control', 'border_focus',
    'text_primary', 'text_secondary', 'text_muted', 'text_disabled', 'text_oncolor', 'text_link',
    'accent', 'accent_fill', 'accent_fill_hover', 'accent_fill_active', 'accent_fill_border',
    'success.mark', 'success.tint_bg', 'success.tint_text',
    'warning.mark', 'warning.tint_bg', 'warning.tint_text',
    'danger.mark', 'danger.tint_bg', 'danger.tint_text',
    'info.mark', 'info.tint_bg', 'info.tint_text',
    'neutral.mark', 'neutral.tint_bg', 'neutral.tint_text',
    'danger_fill', 'danger_fill_hover', 'danger_fill_active', 'danger_fill_border',
    'progress_track', 'progress_fill', 'progress_fill_warn', 'progress_fill_error',
    'rail_selected_bg', 'rail_selected_marker', 'overlay_locked',
    'ansi.0', 'ansi.1', 'ansi.2', 'ansi.3', 'ansi.4', 'ansi.5', 'ansi.6', 'ansi.7',
]


def flatten(T):
    out = []
    for key in ORDER:
        if '.' in key:
            head, tail = key.split('.')
            value = T[head][int(tail)] if head == 'ansi' else T[head][tail]
        else:
            value = T[key]
        if isinstance(value, tuple):  # (colour, opacity)
            value = '%s@%d' % (value[0], round(value[1] * 100))
        out.append(value)
    return out


def case(name, seeds, dark, hc=False, accent=None):
    T = D.derive(seeds, dark, accent_override=accent, hc=hc)
    return {
        'name': name, 'dark': dark, 'high_contrast': hc, 'accent': accent,
        'seeds': [seeds[n] for n in D.SEEDS], 'tokens': flatten(T),
    }


def main():
    data = json.load(open(os.path.join(ROOT, 'design', 'redesign', 'themes.json')))
    cases = []
    by_id = {}
    for th in data['themes']:
        hc = th.get('high_contrast', False)
        by_id[th['id']] = th
        cases.append(case(th['id'], th['seeds'], th['dark'], hc))
        for a in data['accents']:
            value = a['dark' if th['dark'] else 'light']
            cases.append(case('%s+%s' % (th['id'], a['id']), th['seeds'], th['dark'], hc, value))

    # Accents nobody would pick: each one drives the chromatic nudge, the fill
    # loop or the choice of label colour somewhere different.
    awkward = ['#7A4A2E', '#000000', '#FFFFFF', '#808080', '#0000FF', '#FF0000', '#00FF00',
               '#FFFF00', '#3A3A3A', '#C8C8C8', '#102040', '#F5E6D0', '#6B6B00', '#7F7F80']
    for tid in ['graphite', 'paper', 'carbon', 'contrast', 'sage']:
        th = by_id[tid]
        for a in awkward:
            cases.append(case('%s+%s' % (tid, a), th['seeds'], th['dark'],
                              th.get('high_contrast', False), a))

    # Every built-in with its kind flipped and with high contrast forced on:
    # seeds that were chosen for one set of rules, run through the other.
    for th in data['themes']:
        cases.append(case(th['id'] + '/flipped', th['seeds'], not th['dark'], False))
        cases.append(case(th['id'] + '/hc', th['seeds'], th['dark'], True))

    # Degenerate themes.
    def flat(c):
        return {n: c for n in D.SEEDS}
    for c in ['#000000', '#FFFFFF', '#808080', '#7F7F7F', '#FF00FF']:
        for dark in (True, False):
            kind = 'dark' if dark else 'light'
            cases.append(case('flat%s/%s' % (c, kind), flat(c), dark))
            cases.append(case('flat%s/%s/hc' % (c, kind), flat(c), dark, True))

    rng = random.Random(20261210)

    def rnd():
        return '#%02X%02X%02X' % (rng.randrange(256), rng.randrange(256), rng.randrange(256))

    # A seeded random batch. Not themes; inputs.
    for i in range(160):
        seeds = {n: rnd() for n in D.SEEDS}
        dark = rng.random() < 0.5
        hc = rng.random() < 0.25
        accent = rnd() if rng.random() < 0.3 else None
        cases.append(case('random-%03d' % i, seeds, dark, hc, accent))

    # Plausible themes with a few things wrong, which is what a person makes.
    ids = sorted(by_id)
    for i in range(60):
        base = dict(by_id[rng.choice(ids)]['seeds'])
        dark = D.lum(base['canvas']) < 0.3
        for n in rng.sample(D.SEEDS, 3):
            base[n] = D.mix(base[n], rnd(), rng.choice([0.2, 0.5, 0.8]))
        cases.append(case('nearly-%03d' % i, base, dark, False))

    path = os.path.join(HERE, 'theme_vectors.json')
    with open(path, 'w', newline='\n') as f:
        f.write('{\n')
        f.write('  "note": %s,\n' % json.dumps(
            'Generated by theme_vectors.py from design/redesign/tools/derive.py. Do not edit.'))
        f.write('  "seed_order": %s,\n' % json.dumps(D.SEEDS))
        f.write('  "token_order": %s,\n' % json.dumps(ORDER))
        f.write('  "cases": [\n')
        f.write(',\n'.join('    ' + json.dumps(c, separators=(',', ':')) for c in cases))
        f.write('\n  ]\n}\n')
    print('%d cases -> %s' % (len(cases), path))


if __name__ == '__main__':
    main()
