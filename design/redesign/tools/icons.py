import re, os
ROOT=r'C:/Users/Andreas/workspace/nested-lab-appliance/node_modules/lucide-react/dist/esm/icons'
_cache={}
def _load(name):
    p=os.path.join(ROOT,name+'.mjs')
    src=open(p,encoding='utf-8').read()
    m=re.search(r"export \{ default \} from '\./([\w-]+)\.mjs'",src)
    if m: return _load(m.group(1))
    out=[]
    for tag,body in re.findall(r'\[\s*"(\w+)",\s*\{([^}]*)\}\s*\]',src):
        attrs=[(k,v) for k,v in re.findall(r'(\w+):\s*"([^"]*)"',body) if k!='key']
        out.append('<%s %s/>'%(tag,' '.join('%s="%s"'%(k,v) for k,v in attrs)))
    assert out, name
    return ''.join(out)
def ic(name,size=16,cls='',style=''):
    if name not in _cache: _cache[name]=_load(name)
    c=(' class="%s"'%cls) if cls else ''
    s=(' style="%s"'%style) if style else ''
    return ('<svg%s%s width="%d" height="%d" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" '
            'stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">%s</svg>')%(c,s,size,size,_cache[name])
MARK_D="M 15.36 99.84 A 84.48 84.48 0 0 1 99.84 15.36 L 395.52 15.36 A 42.24 42.24 0 0 1 437.76 57.6 L 437.76 80.832 A 19.008 19.008 0 0 1 418.752 99.84 L 245.568 99.84 A 19.008 19.008 0 0 0 226.56 118.848 L 226.56 334.272 A 19.008 19.008 0 0 1 207.552 353.28 L 34.368 353.28 A 19.008 19.008 0 0 1 15.36 334.272 Z"
def mark(size=16):
    return ('<svg width="%d" height="%d" viewBox="0 0 512 512" fill="currentColor" aria-hidden="true"><path d="%s"/>'
            '<path d="%s" transform="translate(58.88 58.88) rotate(180 226.56 226.56)"/></svg>')%(size,size,MARK_D,MARK_D)
def used(): return sorted(_cache)
if __name__=='__main__':
    print(ic('terminal')); print(ic('shield-alert')); print(ic('a-large-small'))
