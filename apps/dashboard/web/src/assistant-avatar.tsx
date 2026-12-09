import { Bot } from "lucide-react"
import { useEffect, useState } from "react"
import { request, type AssistantChat } from "./bridge"

export function AssistantAvatar({ assistant }: { assistant: AssistantChat }) {
  const revision = assistant.avatar_revision
  const [image, setImage] = useState<{ revision: string; data: string } | null>(null)
  useEffect(() => {
    if (!revision) return
    let current = true
    request<string>({ action: "assistant_avatar", assistant: assistant.id, revision }).then(
      data => { if (current) setImage({ revision, data }) },
      () => { if (current) setImage(null) },
    )
    return () => { current = false }
  }, [assistant.id, revision])

  return <span className="grid size-8 shrink-0 place-items-center overflow-hidden rounded-lg border bg-[#f7f7f7] text-muted-foreground">
    {image && image.revision === revision
      ? <img className="size-full object-cover" alt="" src={`data:image/png;base64,${image.data}`} />
      : <Bot size={16} aria-hidden />}
  </span>
}
