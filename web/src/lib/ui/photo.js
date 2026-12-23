/** Centre-crops any picture to a small square JPEG data URL, in the browser. */
export async function squarePhoto(file, size = 96) {
	const image = await createImageBitmap(file);
	const side = Math.min(image.width, image.height);
	const canvas = document.createElement('canvas');
	canvas.width = canvas.height = size;
	canvas.getContext('2d').drawImage(image, (image.width - side) / 2, (image.height - side) / 2, side, side, 0, 0, size, size);
	image.close();
	return canvas.toDataURL('image/jpeg', 0.85);
}
