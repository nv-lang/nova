import subprocess,collections,sys
def syms(b):
    d=collections.Counter()
    for l in subprocess.check_output(["nm","-S","--size-sort",b]).split(b"\n"):
        p=l.split()
        if len(p)==4: d[p[3].decode()]+=int(p[1],16)
    return d
o,n=syms(sys.argv[1]),syms(sys.argv[2])
delta={k:n.get(k,0)-o.get(k,0) for k in set(o)|set(n)}
delta={k:v for k,v in delta.items() if v}
pos=sorted([(v,k) for k,v in delta.items() if v>0],reverse=True)
neg=[(v,k) for k,v in delta.items() if v<0]
print("sum+",sum(v for v,_ in pos),"n+",len(pos)," sum-",sum(v for v,_ in neg),"n-",len(neg), "net", sum(delta.values()))
new=[(v,k) for v,k in pos if k not in o]
print("new symbols:",len(new),"bytes",sum(v for v,_ in new))
for v,k in new[:30]: print("  NEW",v,k)
gr=[(v,k) for v,k in pos if k in o]
print("grown:",len(gr),"bytes",sum(v for v,_ in gr))
for v,k in gr[:15]: print("  GROW",v,k,o[k],"->",n[k])
for v,k in neg[:8]: print("  SHRINK",-v,k)
