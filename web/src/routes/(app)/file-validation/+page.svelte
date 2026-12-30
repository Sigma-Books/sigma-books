<script lang="ts">
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import FileValidation from '#lib/composants/file-validation/FileValidation.svelte';
	import IdentiteDossier from '#lib/composants/IdentiteDossier.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head>
	<title>À valider — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>À valider</h1>
	<MessageErreur erreur={data.contenu.erreur} contexte="La file n’a pas pu être chargée." />
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	<h1>À valider — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="file-validation"
		role={contexte.membre.role}
	/>
	<IdentiteDossier nom={contexte.nomDossier.nom} devise={contexte.regional.devise} />
	{#key data.contenu}
		<FileValidation
			cabinet={contexte.cabinet}
			dossier={contexte.dossier}
			regional={contexte.regional}
			role={contexte.membre.role}
			initiale={valeur}
		/>
	{/key}
{/if}
