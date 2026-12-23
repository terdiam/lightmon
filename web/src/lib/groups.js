// The looks a host group can have. Stored by name; the server accepts any plain word.
/** Colours are the --group-* variables in app.css. Red and green are left to statuses. */
export const COLORS = { gray: 'Gray', blue: 'Blue', teal: 'Teal', violet: 'Violet', pink: 'Pink', orange: 'Orange', olive: 'Olive' };
/** Keys of ICONS in ui/icons.js. */
export const GROUP_ICONS = {
	cluster: 'Cluster', server: 'Server', disk: 'Database', container: 'Container', network: 'Network', cloud: 'Cloud', globe: 'Globe', gpu: 'GPU',
	shield: 'Shield', lock: 'Lock', building: 'Building', home: 'Home', code: 'Code', flask: 'Test', cart: 'Shop', users: 'People'
};
/** What to show; names this version does not know become the default. */
export const look = (group) => ({
	icon: Object.hasOwn(GROUP_ICONS, group?.icon) ? group.icon : 'cluster',
	color: Object.hasOwn(COLORS, group?.color) ? group.color : 'gray'
});
