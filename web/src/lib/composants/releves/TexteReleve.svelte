<!--
	Texte issu d'un fichier de relevé (libellé, référence, identifiant) : donnée hostile. Affiché comme
	TEXTE (échappé par Svelte, jamais en HTML), isolé par `<bdi>` pour qu'un caractère de direction
	d'écriture ne déborde pas, avec les alertes que le serveur lui attache (formule de tableur,
	caractère bidirectionnel). Un texte à formule est conservé tel quel et n'est jamais exécuté ; sa
	neutralisation à l'export est du ressort de l'export (`versCsv`).
-->
<script lang="ts">
	import type { AlerteLigne } from '#lib/api/releves.ts';
	import { messageAlerteLigne, texteCourt } from '#lib/tresorerie.ts';

	interface Props {
		texte: string | null;
		alertes?: readonly AlerteLigne[];
		/** Champ de la ligne que le texte représente : seules les alertes de ce champ sont montrées. */
		champ?: string;
	}

	let { texte, alertes = [], champ }: Props = $props();
	const siennes = $derived(
		champ === undefined ? alertes : alertes.filter((a) => a.champ === champ)
	);
</script>

{#if texte === null || texte === ''}
	<span class="aide">—</span>
{:else}
	<bdi>{texteCourt(texte, 300)}</bdi>
	{#each siennes as a (`${a.champ}:${a.code}`)}
		<span class="badge" title={messageAlerteLigne(a.code)}>
			<span class="sr-only">Alerte : </span>{messageAlerteLigne(a.code)}
		</span>
	{/each}
{/if}
