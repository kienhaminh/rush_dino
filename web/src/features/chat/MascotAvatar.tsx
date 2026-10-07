import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";

export function MascotAvatar({
  size = 56,
  className = "",
}: {
  size?: number;
  className?: string;
}) {
  return (
    <svg
      className={cn("chrex shrink-0", className)}
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 256 256"
      width={size}
      height={size}
      aria-hidden="true"
    >
      <g>
        <g>
          <g>
            <g data-part="pose">
              <g>
                <path
                  d="M 218 120 C 225.73 120 232 126.27 232 134 C 232 141.73 225.73 148 218 148 C 210.27 148 204 141.73 204 134 C 204 126.27 210.27 120 218 120 Z"
                  fill="#4c4cc5"
                />
                <path
                  d="M 206 83 C 215.39 83 223 90.61 223 100 C 223 109.39 215.39 117 206 117 C 196.61 117 189 109.39 189 100 C 189 90.61 196.61 83 206 83 Z"
                  fill="#4c4cc5"
                />
                <path
                  d="M 182 49 C 193.60 49 203 58.40 203 70 C 203 81.60 193.60 91 182 91 C 170.40 91 161 81.60 161 70 C 161 58.40 170.40 49 182 49 Z"
                  fill="#4c4cc5"
                />
                <path
                  d="M 138 36 C 151.26 36 162 46.74 162 60 C 162 73.26 151.26 84 138 84 C 124.74 84 114 73.26 114 60 C 114 46.74 124.74 36 138 36 Z"
                  fill="#4c4cc5"
                />
              </g>
              <path
                d="M 128 58 C 170 58 200 80 210 112 C 220 140 226 168 220 192 C 212 220 176 232 128 232 C 80 232 44 220 36 192 C 30 168 36 140 46 112 C 56 80 86 58 128 58 Z"
                fill="#747cfe"
              />
              <path
                d="M 54 197 C 82 185 174 185 202 197 C 198 214 170 226 128 227 C 86 226 58 214 54 197 Z"
                fill="#e6eafe"
              />
              <path
                d="M 128 154 C 160.03 154 186 163.85 186 176 C 186 188.15 160.03 198 128 198 C 95.97 198 70 188.15 70 176 C 70 163.85 95.97 154 128 154 Z"
                fill="#929efe"
              />
              <g data-part="face">
                <g data-part="brow">
                  <path
                    d="M 78 86 C 84 80 94 79 103 82"
                    fill="none"
                    stroke="#39399e"
                    strokeWidth="6"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                </g>
                <g data-part="brow">
                  <path
                    d="M 150 82 C 158 73 170 71 180 76"
                    fill="none"
                    stroke="#39399e"
                    strokeWidth="6"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                </g>
                <g data-part="eye">
                  <ellipse cx="92" cy="120" rx="21" ry="25" fill="#ffffff" />
                  <g data-part="pupil">
                    <ellipse
                      cx="92"
                      cy="117"
                      rx="14"
                      ry="16.5"
                      fill="#5e60e8"
                    />
                    <ellipse cx="92" cy="117" rx="10" ry="12" fill="#171827" />
                    <ellipse cx="88" cy="111" rx="4" ry="4" fill="#ffffff" />
                    <ellipse
                      cx="95.5"
                      cy="122"
                      rx="1.8"
                      ry="1.8"
                      fill="#ffffff"
                    />
                  </g>
                </g>
                <g data-part="eye">
                  <ellipse cx="164" cy="120" rx="21" ry="25" fill="#ffffff" />
                  <g data-part="pupil">
                    <ellipse
                      cx="164"
                      cy="117"
                      rx="14"
                      ry="16.5"
                      fill="#5e60e8"
                    />
                    <ellipse cx="164" cy="117" rx="10" ry="12" fill="#171827" />
                    <ellipse cx="160" cy="111" rx="4" ry="4" fill="#ffffff" />
                    <ellipse
                      cx="167.5"
                      cy="122"
                      rx="1.8"
                      ry="1.8"
                      fill="#ffffff"
                    />
                  </g>
                </g>
                <g>
                  <ellipse cx="114" cy="168" rx="3.8" ry="4.8" fill="#171827" />
                  <ellipse cx="142" cy="168" rx="3.8" ry="4.8" fill="#171827" />
                </g>
                <g>
                  <path
                    d="M 100 192 C 112 202 144 202 156 192 C 155 208 142 219 128 219 C 114 219 101 208 100 192 Z"
                    fill="#6e1f3a"
                  />
                  <ellipse cx="128" cy="212" rx="13" ry="6" fill="#ff7f96" />
                  <path
                    d="M 137 198.5 L 146 197 C 146.5 202.5 144.5 205.5 142 205.5 C 139 205.5 137 202.5 137 198.5 Z"
                    fill="#ffffff"
                  />
                </g>
                <path
                  d="M 99 191 C 112 202 144 202 157 191"
                  fill="none"
                  stroke="#171827"
                  strokeWidth="4.5"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
                <g>
                  <ellipse
                    cx="60"
                    cy="172"
                    rx="13"
                    ry="8"
                    fill="#ff8fae"
                    fillOpacity="0.4"
                  />
                  <ellipse
                    cx="60"
                    cy="172"
                    rx="8"
                    ry="5"
                    fill="#ff8fae"
                    fillOpacity="0.8"
                  />
                </g>
                <g>
                  <ellipse
                    cx="196"
                    cy="172"
                    rx="13"
                    ry="8"
                    fill="#ff8fae"
                    fillOpacity="0.4"
                  />
                  <ellipse
                    cx="196"
                    cy="172"
                    rx="8"
                    ry="5"
                    fill="#ff8fae"
                    fillOpacity="0.8"
                  />
                </g>
              </g>
            </g>
          </g>
        </g>
      </g>
    </svg>
  );
}

export function ChatMascotHeader({ compact = false }: { compact?: boolean }) {
  return (
    <div
      className={compact ? "flex shrink-0 items-center gap-2" : "chat-mascot"}
    >
      <MascotAvatar size={compact ? 44 : 56} />
      <Badge variant="secondary">Dino</Badge>
    </div>
  );
}
