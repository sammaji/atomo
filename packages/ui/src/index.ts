// @atomo/ui: Atomo's component library. The components are built on
// shadcn/ui (Radix primitives + Tailwind CSS); the shell imports
// `@atomo/ui/styles.css` once. Plugins use these components, never the
// shadcn layer directly, so their API stays stable when the look changes.

export { cn } from "./lib/utils";
export { Icon, iconNames, isIconName, type IconName, type IconRef, type IconProps } from "./atomo/icons";
export { Stack, Inline, Grid, Split, ScrollView, type Space, type StackProps, type InlineProps, type GridProps, type SplitProps, type ScrollViewProps } from "./atomo/layout";
export { Text, Heading, Code, Link, Badge, Kbd, Divider, type TextProps, type HeadingProps, type BadgeProps } from "./atomo/text";
export {
  Button,
  IconButton,
  TextField,
  SearchField,
  Select,
  Checkbox,
  Switch,
  Slider,
  SegmentedControl,
  type ButtonProps,
  type IconButtonProps,
  type TextFieldProps,
  type SearchFieldProps,
  type SelectItem,
  type SelectProps,
  type CheckboxProps,
  type SwitchProps,
  type SliderProps,
  type SegmentedControlProps,
} from "./atomo/inputs";
export { Progress, Spinner, Banner, EmptyState, Skeleton, Card, Toaster, toast, type ProgressProps, type BannerProps, type EmptyStateProps, type CardProps } from "./atomo/feedback";
export {
  PropertyList,
  Tabs,
  Disclosure,
  Table,
  DataTable,
  Toolbar,
  sortRows,
  type PropertyListProps,
  type TabsProps,
  type DisclosureProps,
  type TableProps,
  type TableColumn,
  type TableSort,
  type DataTableProps,
  type DataTableColumn,
  type DataTableRow,
  type ToolbarProps,
} from "./atomo/data";
export { ListBox, Tree, navigateIndex, flattenTree, type ListBoxItemData, type ListBoxProps, type TreeNode, type TreeProps } from "./atomo/collections";
export { DataList, DATA_LIST_MAX_ROWS, type DataRow, type DataSource, type DataListProps } from "./atomo/dataList";
export { Menu, MenuButton, ContextMenu, type MenuEntry, type MenuItemData, type MenuProps, type MenuButtonProps, type ContextMenuProps } from "./atomo/menu";
export { Dialog, Popover, Tooltip, UiProvider, type DialogProps, type PopoverProps, type TooltipProps, type Placement } from "./atomo/overlays";
export { InlineEdit, inlineEditKeyAction, type InlineEditProps, type InlineEditAction } from "./atomo/inlineEdit";
export { Form, FormField, type FormProps, type FormFieldProps } from "./atomo/form";
export { defaultsFromSchema, validateAgainstSchema, labelOf, type JsonSchema } from "./atomo/schema";
export { CodeEditor, type CodeEditorProps, type CodeLanguage, type EditorEdit, type EditorSelection } from "./atomo/editor/CodeEditor";
export { Markdown, type MarkdownProps } from "./atomo/markdown/Markdown";
export { parseMarkdown, isFollowableLink, type Block as MarkdownBlock, type Inline as MarkdownInline } from "./atomo/markdown/parse";
export { Treemap } from "./atomo/charts/Treemap";
export { Sunburst } from "./atomo/charts/Sunburst";
export { pathTo, formatValue, type ChartNode, type HierarchyChartProps } from "./atomo/charts/hierarchy";
export { DiffView, type DiffViewProps, type DiffAction, type DiffHunkEvent, type DiffLineEvent } from "./atomo/diff/DiffView";
export { parseUnifiedDiff, hunkPatch, linesPatch, diffStats, type DiffFile, type DiffHunk, type DiffLine, type DiffStats } from "./atomo/diff/parse";
export { Command, CommandInput, CommandList, CommandEmpty, CommandGroup, CommandItem, CommandSeparator, CommandShortcut } from "./shadcn/command";
