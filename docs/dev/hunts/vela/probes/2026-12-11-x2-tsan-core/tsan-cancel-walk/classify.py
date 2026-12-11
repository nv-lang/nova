import re,sys
for path in sys.argv[1:]:
    txt=open(path,errors='replace').read()
    blocks=txt.split('WARNING: ThreadSanitizer: ')[1:]
    from collections import Counter
    c=Counter()
    for b in blocks:
        lines=b.splitlines()
        locs=[]
        for i,l in enumerate(lines):
            if re.match(r'\s*(Write|Read|Atomic|Previous)',l) or 'Previous' in l[:40]:
                for k in range(1,3):
                    if i+k<len(lines):
                        m=re.search(r'nova_rt/(\w[\w.]*):(\d+)',lines[i+k])
                        if m: locs.append(f"{m.group(1)}:{m.group(2)}"); break
        c[' -> '.join(dict.fromkeys(locs))]+=1
    print(path.split('/')[-1], 'total', len(blocks))
    for k,v in c.most_common(): print('  ',v,k)
