import json
from derive import *
TH=THEMES['themes']
D={t['id']:derive(t['seeds'],t['dark'],hc=t.get('high_contrast',False)) for t in TH}
def flat(T):
    o={}
    for k,v in T.items():
        if k=='ansi': 
            for i,c in enumerate(v): o['ansi[%d]'%i]=c
        elif isinstance(v,dict):
            for kk,vv in v.items(): o['%s.%s'%(k,kk)]=vv
        elif isinstance(v,tuple): o[k]='%s @ %d%%'%(v[0],round(v[1]*100))
        else: o[k]=v
    return o
G=D['graphite']
c=lambda a,b:'%.2f'%cr(a,b)
print('### GRAPHITE CONTRASTS')
for tn in ['text_primary','text_secondary','text_muted','text_disabled']:
    print(tn,G[tn],'rail',c(G[tn],G['bg_rail']),'canvas',c(G[tn],G['bg_canvas']),'surface',c(G[tn],G['bg_surface']),'raised',c(G[tn],G['bg_raised']))
print('accent',G['accent'],'canvas',c(G['accent'],G['bg_canvas']),'surface',c(G['accent'],G['bg_surface']),'raised',c(G['accent'],G['bg_raised']),'rail',c(G['accent'],G['bg_rail']))
for v in ['accent_fill','accent_fill_hover','accent_fill_active']: print(v,G[v],'on',c(G['text_oncolor'],G[v]))
print('fill border',G['accent_fill_border'],c(G['accent_fill_border'],G['bg_surface']))
print('border_control',G['border_control'],'surface',c(G['border_control'],G['bg_surface']),'raised',c(G['border_control'],G['bg_raised']),'input',c(G['border_control'],G['bg_input']),'canvas',c(G['border_control'],G['bg_canvas']))
print('border_subtle',c(G['border_subtle'],G['bg_surface']),'strong',G['border_strong'],c(G['border_strong'],G['bg_surface']),'focus',c(G['border_focus'],G['bg_canvas']),c(G['border_focus'],G['bg_rail']))
for s in ['success','warning','danger','info','neutral']:
    print(s,G[s],'mark/surface',c(G[s]['mark'],G['bg_surface']),'tint',c(G[s]['tint_text'],G[s]['tint_bg']))
for v in ['danger_fill','danger_fill_hover','danger_fill_active']: print(v,G[v],c('#FFFFFF',G[v]))
print('dfb',G['danger_fill_border'],c(G['danger_fill_border'],G['bg_surface']))
print('prog',c(G['progress_fill'],G['progress_track']),'sel text',c(G['text_primary'],G['bg_selected']),'railsel',c(G['text_primary'],G['rail_selected_bg']),'input',c(G['text_primary'],G['bg_input']),'muted/input',c(G['text_muted'],G['bg_input']))
print('ansi',G['ansi'],[c(x,G['bg_code']) for x in G['ansi'][1:]])
print()
print('### SUMMARY')
print('| Theme | Body text (worst surface) | Secondary | Muted | Control border | Accent as text | Text on accent fill | Badge text on tint (worst) | Status mark (worst) | Seeds nudged |')
print('|---|---|---|---|---|---|---|---|---|---|')
for t in TH:
    T=D[t['id']]; S=[T['bg_rail'],T['bg_canvas'],T['bg_surface'],T['bg_raised']]
    mn=lambda col,bgs: min(cr(col,b) for b in bgs)
    nudged=[]
    if T['text_muted']!=t['seeds']['text_muted'].upper(): nudged.append('text_muted→%s'%T['text_muted'])
    if T['accent']!=t['seeds']['accent'].upper(): nudged.append('accent→%s'%T['accent'])
    for s in ['success','warning','danger','info']:
        if T[s]['mark']!=t['seeds'][s].upper(): nudged.append('%s→%s'%(s,T[s]['mark']))
    print('| %s | %.2f | %.2f | %.2f | %.2f | %.2f | %.2f (%s) | %.2f | %.2f | %s |'%(t['name'],mn(T['text_primary'],S),mn(T['text_secondary'],S),mn(T['text_muted'],S),
      mn(T['border_control'],[T['bg_surface'],T['bg_raised'],T['bg_input'],T['bg_canvas']]),mn(T['accent'],[T['bg_canvas'],T['bg_surface'],T['bg_raised']]),
      min(cr(T['text_oncolor'],T[v]) for v in ['accent_fill','accent_fill_hover','accent_fill_active']),'dark ink' if T['text_oncolor']=='#111111' else 'white',
      min(cr(T[s]['tint_text'],T[s]['tint_bg']) for s in ['success','warning','danger','info','neutral']),
      min(cr(T[s]['mark'],b) for s in ['success','warning','danger','info'] for b in [T['bg_surface'],T['bg_canvas'],T['bg_raised'],T['bg_rail']]),', '.join(nudged) or 'none'))
print()
print('### VECTORS')
keys=list(flat(G).keys())
print('| Token | '+' | '.join(t['name'] for t in TH)+' |')
print('|---|'+'---|'*len(TH))
for k in keys:
    print('| `%s` | '%k+' | '.join('`%s`'%flat(D[t['id']])[k] for t in TH)+' |')
print()
print('### SEEDS')
print('| id | Name | Kind | '+' | '.join('`%s`'%s for s in SEEDS)+' |')
print('|---|---|---|'+'---|'*12)
for t in TH: print('| `%s` | %s | %s | '%(t['id'],t['name'],('dark' if t['dark'] else 'light')+(' HC' if t.get('high_contrast') else ''))+' | '.join('`%s`'%t['seeds'][s] for s in SEEDS)+' |')
# accent sweep summary
print('\n### ACCENTS')
for a in THEMES['accents']:
    row=[]
    for t in TH:
        T=derive(t['seeds'],t['dark'],accent_override=a['dark' if t['dark'] else 'light'],hc=t.get('high_contrast',False))
        row.append('%s/%s'%(T['accent'],'D' if T['text_oncolor']=='#111111' else 'W'))
    print(a['id'],a['dark'],a['light'],' '.join(row))
