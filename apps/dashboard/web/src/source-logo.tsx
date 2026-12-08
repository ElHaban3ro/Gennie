import { useEffect, useRef, useState } from "react"
import { CalendarDays, Globe2 } from "lucide-react"
import { request, type Assignment, type LogoSource } from "./bridge"

const logos = new Map<string, Promise<string | null>>()

function cachedLogo(key: string, source: LogoSource) {
  const cached = logos.get(key)
  if (cached) return cached

  if (logos.size >= 128) {
    const oldest = logos.keys().next().value
    if (oldest !== undefined) logos.delete(oldest)
  }
  const result = request<string | null>({ action: "source_logo", source }).catch(() => {
    logos.delete(key)
    return null
  })
  logos.set(key, result)
  return result
}

export function webLogo(url: string | undefined | null): LogoSource | null {
  if (!url) return null
  try {
    const parsed = new URL(url)
    return parsed.protocol === "https:" || parsed.protocol === "http:" ? { kind: "web", url: parsed.origin } : null
  } catch {
    return null
  }
}

export function assignmentLogo(item: Assignment) {
  const app = item.document?.applications?.[0]
  const name = app?.name || item.title || "Encargo"
  const source = app?.kind === "desktop" ? { kind: "desktop" as const, name } : webLogo(app?.url)
  return { name, source }
}

export function SourceLogo({ source, name, size = "size-9 rounded-lg" }: {
  source: LogoSource | null; name: string; size?: string
}) {
  const ref = useRef<HTMLSpanElement>(null)
  const kind = source?.kind
  const identity = source?.kind === "web" ? source.url : source?.name
  const key = kind && identity ? `${kind}:${identity}` : ""
  const [image, setImage] = useState<{ key: string; url: string } | null>(null)

  useEffect(() => {
    if (!key || !kind || !identity || !ref.current) return
    let active = true
    const source: LogoSource = kind === "web" ? { kind, url: identity } : { kind, name: identity }
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return
      observer.disconnect()
      void cachedLogo(key, source).then(url => { if (active && url) setImage({ key, url }) })
    })
    observer.observe(ref.current)
    return () => { active = false; observer.disconnect() }
  }, [key, kind, identity])

  return <span ref={ref} aria-hidden data-slot="source-logo"
    className={`grid shrink-0 place-items-center overflow-hidden border border-border bg-background font-medium text-muted-foreground ${size}`}>
    {image?.key === key ? <img src={image.url} alt="" className="size-full object-contain p-[12%]" onError={() => setImage(null)} />
      : <span className="leading-none">{Array.from(name.trim())[0]?.toLocaleUpperCase() || <Globe2 size={16} />}</span>}
  </span>
}

export function AssignmentIcon({ item }: { item: Assignment }) {
  const { name, source } = assignmentLogo(item)
  return <span className="relative grid size-8 shrink-0 place-items-center rounded-md border border-border bg-background text-muted-foreground" aria-hidden>
    <CalendarDays className="size-4.5!" />
    {(item.document?.applications?.length ?? 0) > 0 && <span className="absolute -right-1 -bottom-1">
      <SourceLogo source={source} name={name} size="size-4 rounded-[4px] text-[8px]" />
    </span>}
  </span>
}
