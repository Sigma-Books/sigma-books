// File de validation d'un dossier (`?cabinet=<uuid>&dossier=<uuid>`).
import { listerFile } from '#lib/api/file-validation.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) =>
	chargerDossier(url, ({ cabinet, dossier }) => listerFile(api, cabinet, dossier));
