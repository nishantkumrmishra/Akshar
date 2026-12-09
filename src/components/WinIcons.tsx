import type { SVGProps } from "react";
import {
  ArrowCircleDownRegular,
  ArrowEnterLeftRegular,
  ArrowLeftRegular,
  ArrowSwapRegular,
  CheckmarkCircleRegular,
  CheckmarkRegular,
  ChevronDownRegular,
  ChevronUpRegular,
  ClipboardPasteRegular,
  CopyRegular,
  DeleteRegular,
  DesktopRegular,
  DismissRegular,
  type FluentIconsProps,
  HistoryRegular,
  KeyboardRegular,
  MicRegular,
  OpenRegular,
  OptionsRegular,
  ReOrderDotsVerticalRegular,
  SearchRegular,
  SettingsRegular,
  SquareMultipleRegular,
  SquareRegular,
  SubtractRegular,
  WeatherMoonRegular,
  WeatherSunnyRegular,
} from "@fluentui/react-icons";

type IconProps = FluentIconsProps;
type SvgIconProps = SVGProps<SVGSVGElement>;

export function SunIcon(props: IconProps) {
  return <WeatherSunnyRegular {...props} />;
}

export function MoonIcon(props: IconProps) {
  return <WeatherMoonRegular {...props} />;
}

export function SettingsIcon(props: IconProps) {
  return <SettingsRegular {...props} />;
}

export function MinimizeIcon(props: IconProps) {
  return <SubtractRegular {...props} />;
}

export function MaximizeIcon(props: IconProps) {
  return <SquareRegular {...props} />;
}

export function RestoreIcon(props: IconProps) {
  return <SquareMultipleRegular {...props} />;
}

export function CloseIcon(props: IconProps) {
  return <DismissRegular {...props} />;
}

export function SwapIcon(props: IconProps) {
  return <ArrowSwapRegular {...props} />;
}

export function CopyIcon(props: IconProps) {
  return <CopyRegular {...props} />;
}

export function CheckIcon(props: IconProps) {
  return <CheckmarkRegular {...props} />;
}

export function CheckCircleIcon(props: IconProps) {
  return <CheckmarkCircleRegular {...props} />;
}

export function ArrowLeftIcon(props: IconProps) {
  return <ArrowLeftRegular {...props} />;
}

export function SlidersIcon(props: IconProps) {
  return <OptionsRegular {...props} />;
}

export function KeyboardIcon(props: IconProps) {
  return <KeyboardRegular {...props} />;
}

export function DownloadCircleIcon(props: IconProps) {
  return <ArrowCircleDownRegular {...props} />;
}

export function MonitorIcon(props: IconProps) {
  return <DesktopRegular {...props} />;
}

export function ChevronUpIcon(props: IconProps) {
  return <ChevronUpRegular {...props} />;
}

export function ChevronDownIcon(props: IconProps) {
  return <ChevronDownRegular {...props} />;
}

export function GripIcon(props: IconProps) {
  return <ReOrderDotsVerticalRegular {...props} />;
}

export function OpenWindowIcon(props: IconProps) {
  return <OpenRegular {...props} />;
}

export function InsertIcon(props: IconProps) {
  return <ArrowEnterLeftRegular {...props} />;
}

export function SearchIcon(props: IconProps) {
  return <SearchRegular {...props} />;
}

export function MicIcon(props: IconProps) {
  return <MicRegular {...props} />;
}

export function StopIcon(props: SvgIconProps) {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 16 16"
      fill="currentColor"
      aria-hidden="true"
      {...props}
    >
      <rect x="3.5" y="3.5" width="9" height="9" rx="1.75" />
    </svg>
  );
}

export function HistoryIcon(props: IconProps) {
  return <HistoryRegular {...props} />;
}

export function PasteIcon(props: IconProps) {
  return <ClipboardPasteRegular {...props} />;
}

export function TrashIcon(props: IconProps) {
  return <DeleteRegular {...props} />;
}

export function ConverterNavIcon(props: SvgIconProps) {
  return (
    <svg
      width="20"
      height="20"
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...props}
    >
      <path d="M4 6h7M7.5 4v2M5.5 6c0 3 2.5 5 4.5 6M9.5 6c-.5 2-2 4-4 5.5" />
      <path d="M11.5 16l3-8 3 8M12.5 13.5h4" />
    </svg>
  );
}

export function ModelsCubeIcon(props: SvgIconProps) {
  return (
    <svg
      width="20"
      height="20"
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...props}
    >
      <path d="m10 2.5 6.5 3.75v7.5L10 17.5l-6.5-3.75v-7.5L10 2.5Z" />
      <path d="M10 10v7.5M10 10l6.5-3.75M10 10 3.5 6.25" />
    </svg>
  );
}

export function SidebarCollapseIcon(props: SvgIconProps) {
  return (
    <svg
      width="20"
      height="20"
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...props}
    >
      <rect x="3" y="3.5" width="14" height="13" rx="2" />
      <path d="M8 3.5v13M13.5 8l-2 2 2 2" />
    </svg>
  );
}
